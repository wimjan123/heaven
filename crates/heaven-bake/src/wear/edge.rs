//! Lace along the opening of a piece: a strip that is sewn on the cloth there and ends a little beyond it. The engine lays it
//! itself, on whoever wears the piece, so any piece can have one and nothing is sewn again for it.

use glam::{Vec2, Vec3};

use super::{layers::Laid, piece::Shell, skin::Wearer};

/// Where it lies. A piece has one name for each kind of opening.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Place {
    /// The lowest end of the body, of both trouser legs, or the upper end of a stocking.
    Hem,
    /// The highest end: a neckline, or the waist of a skirt.
    Neck,
    Cuffs,
}

/// Metres of the strip on the cloth, and beyond the end of it.
const LIES: [f32; 2] = [0.012, 0.028];
/// At a neck nearly all of it lies on the cloth, or it would cover her throat.
const NECK: [f32; 2] = [0.024, 0.009];
/// Rows of the strip from its upper side to its points.
const ROWS: usize = 7;
/// One point of the lace after the other, in metres.
pub const POINT: f32 = 0.030;
/// How wide the picture of the strip is. A narrower one gets smaller holes.
pub const WIDE: f32 = LIES[0] + LIES[1];
/// Shorter openings than this have none, in metres.
const LEAST: f32 = 0.08;

pub struct Strip {
    pub points: Vec<StripPoint>,
    pub triangles: Vec<[u32; 3]>,
}

pub struct StripPoint {
    pub at: Vec3,
    pub normal: Vec3,
    pub along: Vec3,
    /// The point of the shell that it goes with.
    pub spot: u32,
    /// How far along the opening it lies and how far down the strip, in metres of the picture.
    pub uv: Vec2,
}

/// The openings of a piece, each as its points one after the other. The second value says that it closes.
fn loops(shell: &Shell) -> Vec<(Vec<u32>, bool)> {
    let mut uses: std::collections::BTreeMap<[u32; 2], u32> = std::collections::BTreeMap::new();
    for t in &shell.triangles {
        (0..3).map(|k| (t[k], t[(k + 1) % 3])).for_each(|(a, b)| *uses.entry([a.min(b), a.max(b)]).or_default() += 1);
    }
    let mut next: Vec<Vec<u32>> = vec![Vec::new(); shell.points.len()];
    for ([a, b], _) in uses.into_iter().filter(|([a, b], many)| *many == 1 && shell.open[*a as usize] && shell.open[*b as usize]) {
        next[a as usize].push(b);
        next[b as usize].push(a);
    }
    let mut seen = vec![false; shell.points.len()];
    // What has an end begins there, and the rest goes round.
    let mut starts: Vec<u32> = (0..next.len() as u32).filter(|k| !next[*k as usize].is_empty()).collect();
    starts.sort_by_key(|k| next[*k as usize].len() != 1);
    let mut out = Vec::new();
    for start in starts {
        if seen[start as usize] {
            continue;
        }
        let (mut row, mut at) = (vec![start], start);
        seen[start as usize] = true;
        while let Some(to) = next[at as usize].iter().copied().find(|it| !seen[*it as usize]) {
            seen[to as usize] = true;
            row.push(to);
            at = to;
        }
        let closed = row.len() > 2 && next[at as usize].contains(&start);
        out.push((row, closed));
    }
    out
}

/// The openings that `place` means on this piece.
fn chosen(it: &Laid, place: Place) -> Vec<(Vec<u32>, bool)> {
    let shell = &it.piece.shell;
    let long = |row: &[u32]| row.windows(2).map(|it| shell.points[it[0] as usize].distance(shell.points[it[1] as usize])).sum::<f32>();
    let mean = |row: &[u32], value: &dyn Fn(usize) -> f32| row.iter().map(|k| value(*k as usize)).sum::<f32>() / row.len() as f32;
    let (arms, body): (Vec<_>, Vec<_>) =
        loops(shell).into_iter().filter(|it| long(&it.0) > LEAST).partition(|it| mean(&it.0, &|k| f32::from(u8::from(shell.arm[k]))) > 0.5);
    if place == Place::Cuffs {
        return arms;
    }
    let high = |row: &[u32]| mean(row, &|k| shell.points[k].z);
    let (low, top) = body.iter().map(|it| high(&it.0)).fold((f32::MAX, f32::MIN), |(low, top), it| (low.min(it), top.max(it)));
    let middle = (low + top) / 2.0;
    let hose = it.piece.about.kind_of == "hose";
    body.into_iter()
        .filter(|(row, _)| {
            let z = high(row);
            match place {
                // Two legs end at the same height, and a stocking only has an upper end.
                Place::Hem => hose || z - low < 0.06,
                // The armholes of something without sleeves are nearly as high, but lie at her sides.
                _ => !hose && z > middle && (top - z < 0.02 || mean(row, &|k| shell.points[k].x).abs() < 0.04),
            }
        })
        .collect()
}

pub fn strip(it: &Laid, wearer: &Wearer, place: Place, gone: &[bool]) -> Strip {
    let (shell, points, ways) = (&it.piece.shell, &it.points, &it.ways);
    let mut out = Strip { points: Vec::new(), triangles: Vec::new() };
    let [inside, beyond] = if place == Place::Neck { NECK } else { LIES };
    for (row, closed) in chosen(it, place) {
        let many = row.len();
        let near = |k: usize, step: isize| {
            let to = k as isize + step;
            row[if closed { to.rem_euclid(many as isize) } else { to.clamp(0, many as isize - 1) } as usize] as usize
        };
        // Out of the cloth at its end, along it: away from the neighbours that lie further in.
        let mut away: Vec<Vec3> = (0..many)
            .map(|k| {
                let own = row[k] as usize;
                let along = (points[near(k, 1)] - points[near(k, -1)]).normalize_or(Vec3::X);
                let side = along.cross(ways[own]).normalize_or(-Vec3::Z);
                let within: Vec3 = shell.around(own).iter().filter(|it| !shell.rim[**it as usize]).map(|it| points[*it as usize] - points[own]).sum();
                if side.dot(within) > 0.0 { -side } else { side }
            })
            .collect();
        for _ in 0..4 {
            let last = away.clone();
            let at = |k: isize| if closed { k.rem_euclid(many as isize) as usize } else { k.clamp(0, many as isize - 1) as usize };
            (0..many).for_each(|k| away[k] = (last[at(k as isize - 1)] + last[k] * 2.0 + last[at(k as isize + 1)]).normalize_or(last[k]));
        }
        // A whole number of points around, so that the last one meets the first.
        let mut far = vec![0.0f32];
        (1..many + usize::from(closed)).for_each(|k| far.push(far[k - 1] + points[near(k, 0)].distance(points[near(k, -1)])));
        let whole = far[far.len() - 1];
        let scale = (whole / POINT).round().max(1.0) * POINT / whole;
        let first = out.points.len() as u32;
        for (k, far) in far.iter().enumerate() {
            let own = near(k, 0);
            let along = (points[near(k, 1)] - points[near(k, -1)]).normalize_or(Vec3::X);
            let out_of = away[k % many];
            for step in 0..ROWS {
                let share = step as f32 / (ROWS - 1) as f32;
                let down = share * (inside + beyond) - inside;
                let from = points[own] + out_of * down;
                let hit = if down < 0.0 { it.near.closest(from, 0.02) } else { None };
                let (mut at, normal, spot, high) = if let Some(hit) = hit {
                    let t = shell.triangles[hit.triangle as usize];
                    (from - hit.way * hit.front, hit.way, t[hit.share.max_position()], it.piece.height[hit.triangle as usize])
                } else {
                    (from, ways[own], own as u32, 0.0)
                };
                at += normal * (it.thick / 2.0 + 0.0008 + high);
                if let Some(skin) = wearer.near.closest(at, 0.05).filter(|skin| skin.front < 0.002) {
                    at += skin.way * (0.002 - skin.front);
                }
                out.points.push(StripPoint { at, normal, along, spot, uv: Vec2::new(far * scale, share * WIDE) });
            }
        }
        for k in 0..far.len() - 1 {
            if [near(k, 0), near(k, 1)].iter().any(|it| gone[*it]) {
                continue;
            }
            for step in 0..ROWS - 1 {
                let at = |a: usize, b: usize| first + ((k + a) * ROWS + step + b) as u32;
                for mut t in [[at(0, 0), at(1, 0), at(0, 1)], [at(1, 0), at(1, 1), at(0, 1)]] {
                    let [a, b, c] = t.map(|k| &out.points[k as usize]);
                    if (b.at - a.at).cross(c.at - a.at).dot(a.normal) < 0.0 {
                        t.swap(1, 2);
                    }
                    out.triangles.push(t);
                }
            }
        }
    }
    out
}
