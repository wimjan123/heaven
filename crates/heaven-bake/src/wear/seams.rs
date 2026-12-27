//! A pattern that goes on over the seams. Every panel of a piece was cut flat with heights of its own, so a level stripe would jump
//! where a sleeve or a back begins. Here one height is found for the whole piece that is as close as it can be to what each panel
//! says, and the same on both sides of every seam. What is left over is spread out where nobody sees it.

use std::collections::HashMap;

use glam::Vec2;

use super::piece::Piece;

/// Raise this when the same piece should come out differently.
pub const VERSION: u32 = 1;
/// Metres between two kinds of panels in the first number, for the shader. `panel` in shaders/looks/prints.slang takes it off again.
const APART: f32 = 4.0;
/// A panel that is lower than this is an edge: a cuff, a collar or a band at the hem.
const EDGE: f32 = 0.105;

/// 1 for the front, 2 for the back, 3 for a sleeve and 4 for an edge.
fn kind(low: Vec2, high: Vec2, arm: bool, ahead: f32) -> f32 {
    // A collar counts from the neckline, and everything else on the body from the floor.
    if high.y - low.y < EDGE || !arm && high.y < 0.35 {
        4.0
    } else if arm {
        3.0
    } else if ahead < 0.0 {
        1.0
    } else {
        2.0
    }
}

/// For each drawn point where it is on the pattern, in metres, with the kind of its panel.
pub fn matched(piece: &Piece) -> Vec<Vec2> {
    let shell = &piece.shell;
    let spot = |k: u32| piece.of[k as usize].as_ref().ok().copied();
    let cloth: Vec<([u32; 3], [u32; 3])> = piece.triangles.iter().filter_map(|t| Some((*t, [spot(t[0])?, spot(t[1])?, spot(t[2])?]))).collect();

    // Points of one panel hang together, because a seam has a point for each side.
    let mut root: Vec<u32> = (0..piece.points.len() as u32).collect();
    fn top(root: &mut [u32], mut k: u32) -> u32 {
        while root[k as usize] != k {
            root[k as usize] = root[root[k as usize] as usize];
            k = root[k as usize];
        }
        k
    }
    for (t, _) in &cloth {
        for k in [t[1], t[2]] {
            let (a, b) = (top(&mut root, t[0]), top(&mut root, k));
            root[a as usize] = b;
        }
    }
    struct Panel {
        low: Vec2,
        high: Vec2,
        arms: i32,
        ahead: f32,
    }
    let mut panels: HashMap<u32, Panel> = HashMap::new();
    for (t, own) in &cloth {
        let it = panels.entry(top(&mut root, t[0])).or_insert(Panel { low: Vec2::MAX, high: Vec2::MIN, arms: 0, ahead: 0.0 });
        for (k, own) in t.iter().zip(own) {
            let at = piece.grain[*k as usize];
            (it.low, it.high) = (it.low.min(at), it.high.max(at));
            it.arms += if shell.arm[*own as usize] { 1 } else { -1 };
            it.ahead += piece.normals[*k as usize].y;
        }
    }

    let height = one_height(&cloth, &piece.grain, shell.points.len());
    let mut out = vec![Vec2::ZERO; piece.points.len()];
    let mut below: HashMap<[u32; 3], [u32; 3]> = HashMap::new();
    for (t, own) in &cloth {
        let it = &panels[&top(&mut root, t[0])];
        let kind = kind(it.low, it.high, it.arms > 0, it.ahead);
        for (k, own) in t.iter().zip(own) {
            out[*k as usize] = Vec2::new(piece.grain[*k as usize].x + APART * kind, height[*own as usize]);
        }
        let mut name = *own;
        name.sort_unstable();
        below.insert(name, *t);
    }
    // What is sewn on has the pattern of the cloth below it.
    for (k, of) in piece.of.iter().enumerate() {
        let Err(tied) = of else { continue };
        let corners = shell.triangles[tied.triangle as usize];
        let mut name = corners;
        name.sort_unstable();
        let Some(drawn) = below.get(&name) else { continue };
        out[k] = corners
            .iter()
            .zip(tied.share.to_array())
            .map(|(own, share)| drawn.iter().find(|k| spot(**k) == Some(*own)).map_or(Vec2::ZERO, |k| out[*k as usize]) * share)
            .sum();
    }
    out
}

/// The height of every point of the shell, from how much each side of a triangle climbs on its own panel.
fn one_height(cloth: &[([u32; 3], [u32; 3])], grain: &[Vec2], many: usize) -> Vec<f32> {
    let sides: Vec<(usize, usize, f64)> = cloth
        .iter()
        .flat_map(|(t, own)| {
            [(0, 1), (1, 2), (2, 0)].map(|(a, b)| (own[a] as usize, own[b] as usize, f64::from(grain[t[b] as usize].y - grain[t[a] as usize].y)))
        })
        .collect();
    let pull = |of: &[f64]| {
        let mut out = vec![0.0; many];
        for (a, b, _) in &sides {
            let d = of[*b] - of[*a];
            out[*b] += d;
            out[*a] -= d;
        }
        out
    };
    let mut wanted = vec![0.0; many];
    // Begin with what the panels say, one of them for each point.
    let mut now = vec![0.0; many];
    for (t, own) in cloth {
        for (k, own) in t.iter().zip(own) {
            now[*own as usize] = f64::from(grain[*k as usize].y);
        }
    }
    let was = now.clone();
    for (a, b, climb) in &sides {
        wanted[*b] += climb;
        wanted[*a] -= climb;
    }
    let sum = |a: &[f64], b: &[f64]| a.iter().zip(b).map(|(a, b)| a * b).sum::<f64>();
    let mut rest: Vec<f64> = wanted.iter().zip(pull(&now)).map(|(a, b)| a - b).collect();
    let mut way = rest.clone();
    let mut size = sum(&rest, &rest);
    let enough = sum(&wanted, &wanted) * 1e-14 + 1e-20;
    for _ in 0..4000 {
        if size <= enough {
            break;
        }
        let pulled = pull(&way);
        let step = size / sum(&way, &pulled).max(1e-30);
        now.iter_mut().zip(&way).for_each(|(it, way)| *it += way * step);
        rest.iter_mut().zip(&pulled).for_each(|(it, pulled)| *it -= pulled * step);
        let next = sum(&rest, &rest);
        way.iter_mut().zip(&rest).for_each(|(way, rest)| *way = rest + *way * (next / size));
        size = next;
    }
    // Nothing says how high all of it is, so the body keeps its own height as well as it can.
    let body: Vec<usize> = (0..many).filter(|k| was[*k] > 0.35).collect();
    let off = body.iter().map(|k| was[*k] - now[*k]).sum::<f64>() / body.len().max(1) as f64;
    now.iter().map(|it| (it + off) as f32).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_seam_has_one_height_and_the_panels_keep_their_own_elsewhere() {
        // Two strips of 21 rows that share a side. The second was cut 7 cm higher and says so all over.
        let rows = 21;
        let mut cloth = Vec::new();
        let mut grain = Vec::new();
        for strip in 0..2usize {
            for row in 0..rows {
                for side in 0..2usize {
                    grain.push(Vec2::new((strip + side) as f32 * 0.1, 0.6 + row as f32 * 0.02 + strip as f32 * 0.07));
                }
            }
        }
        for strip in 0..2u32 {
            for row in 0..rows as u32 - 1 {
                let at = |side: u32, up: u32| (strip * 2 * rows as u32 + (row + up) * 2 + side, (strip + side) * rows as u32 + row + up);
                for t in [[at(0, 0), at(1, 0), at(0, 1)], [at(1, 0), at(1, 1), at(0, 1)]] {
                    cloth.push((t.map(|it| it.0), t.map(|it| it.1)));
                }
            }
        }
        let out = one_height(&cloth, &grain, rows * 3);
        for row in 0..rows - 1 {
            for column in 0..3 {
                assert!((out[column * rows + row + 1] - out[column * rows + row] - 0.02).abs() < 1e-4);
            }
            assert!((out[row] - out[2 * rows + row]).abs() < 1e-4, "both strips agree about row {row}");
        }
    }

    #[test]
    fn a_panel_is_known_by_where_it_lies() {
        let kind = |low: [f32; 2], high: [f32; 2], arm, ahead| kind(low.into(), high.into(), arm, ahead);
        assert_eq!(kind([-0.29, 0.86], [0.29, 1.47], false, -9.0), 1.0);
        assert_eq!(kind([-0.29, 0.86], [0.29, 1.47], false, 9.0), 2.0);
        assert_eq!(kind([-0.17, -0.3], [0.17, 0.17], true, -1.0), 3.0);
        assert_eq!(kind([-0.11, -0.31], [0.11, -0.23], true, 0.0), 4.0);
        assert_eq!(kind([0.0, 0.0], [0.26, 0.2], false, -2.0), 4.0, "a high collar");
    }
}
