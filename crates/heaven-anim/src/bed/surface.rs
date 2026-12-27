//! Work on a small continuous patch across tile boundaries. Only the changed rows go back into the tiles.

use std::sync::Arc;

use glam::{IVec2, Vec2};
use heaven_asset::{Contact, Dent, Dents, Ground, TILE, Tile};

use super::sinks;
use crate::walk::smooth;

const SIDE: i32 = TILE as i32;
fn first(p: IVec2) -> IVec2 {
    p.div_euclid(IVec2::splat(SIDE)) * SIDE
}

fn find(dents: &Dents, p: IVec2) -> Result<usize, usize> {
    dents.tiles.binary_search_by_key(&(p.y, p.x), |t| (t.first.y, t.first.x))
}

// A counter would give a different version on replay, and the same version for different stages of the same print.
fn version(dents: &[Dent]) -> u32 {
    // FNV-1a on fixed 32-bit words. Its value is independent of the Rust version and byte order.
    bytemuck::cast_slice::<Dent, u32>(dents).iter().fold(0x811c9dc5u32, |hash, word| (hash ^ word).wrapping_mul(0x01000193))
}

pub(super) fn high(dents: &Dents, at: Vec2) -> f32 {
    let p = at / dents.cell;
    let base = p.floor().as_ivec2();
    let share = p - base.as_vec2();
    let row = |y| {
        let sample = |x| {
            let at = base + IVec2::new(x, y);
            let origin = first(at);
            let d = at - origin;
            find(dents, origin).map_or(0.0, |i| dents.tiles[i].dents[(d.y * SIDE + d.x) as usize].high)
        };
        sample(0) * (1.0 - share.x) + sample(1) * share.x
    };
    row(0) * (1.0 - share.y) + row(1) * share.y
}

pub(super) fn recover(dents: &mut Dents, half: Option<f32>, gone: f32) {
    let Some(half) = half else { return };
    let left = (-gone.max(0.0) / half).exp2();
    if left == 0.0 {
        dents.tiles.clear();
        return;
    }
    if left == 1.0 {
        return;
    }
    for tile in &mut dents.tiles {
        for d in Arc::make_mut(&mut tile.dents) {
            d.high *= left;
            d.packed *= left;
        }
        tile.version = version(&tile.dents);
    }
}

struct Patch {
    start: IVec2,
    width: usize,
    rows: Vec<Dent>,
}

impl Patch {
    fn new(start: IVec2, end: IVec2) -> Self {
        let size = end - start + IVec2::ONE;
        Self { start, width: size.x as usize, rows: vec![Dent::default(); size.x as usize * size.y as usize] }
    }

    // Visit one strip of a tile at a time. Include one untouched square around every change, even on a tile seam.
    fn transfer(&mut self, dents: &mut Dents, write: bool) {
        let end = self.start + IVec2::new(self.width as i32, (self.rows.len() / self.width) as i32);
        let begin = first(self.start);
        for y in (begin.y..end.y).step_by(TILE) {
            for x in (begin.x..end.x).step_by(TILE) {
                let origin = IVec2::new(x, y);
                let lo = origin.max(self.start);
                let hi = (origin + SIDE).min(end);
                let index = match find(dents, origin) {
                    Ok(i) => i,
                    Err(i) if write && self.touched(lo - 1, hi + 1) => {
                        let blank = Arc::<[Dent]>::from(vec![Dent::default(); TILE * TILE]);
                        dents.tiles.insert(i, Tile { first: origin, version: version(&blank), dents: blank });
                        i
                    }
                    Err(_) => continue,
                };
                let tile = &mut dents.tiles[index];
                let mut changed = false;
                let n = (hi.x - lo.x) as usize;
                for line in lo.y..hi.y {
                    let i = (line - self.start.y) as usize * self.width + (lo.x - self.start.x) as usize;
                    let j = ((line - y) * SIDE + lo.x - x) as usize;
                    if !write {
                        self.rows[i..i + n].copy_from_slice(&tile.dents[j..j + n]);
                    } else if tile.dents[j..j + n] != self.rows[i..i + n] {
                        Arc::make_mut(&mut tile.dents)[j..j + n].copy_from_slice(&self.rows[i..i + n]);
                        changed = true;
                    }
                }
                if changed {
                    tile.version = version(&tile.dents);
                }
            }
        }
    }

    fn touched(&self, lo: IVec2, hi: IVec2) -> bool {
        let size = IVec2::new(self.width as i32, (self.rows.len() / self.width) as i32);
        let lo = (lo - self.start).max(IVec2::ZERO);
        let hi = (hi - self.start).min(size);
        (lo.y..hi.y).any(|y| {
            let row = y as usize * self.width;
            self.rows[row + lo.x as usize..row + hi.x as usize].iter().any(|d| *d != Dent::default())
        })
    }

    // Spread both the peaks and the hollows at the angle of repose. At each point solve
    // |grad h| = slope using the two uphill neighbours. Using Euclidean distance here avoids
    // the eight straight facets of a cone built from horizontal and diagonal steps.
    fn settle(&mut self, rise: f32, loose: bool) {
        let w = self.width;
        let h = self.rows.len() / w;
        let mut cones: Vec<_> = self.rows.iter().map(|d| Vec2::new(d.high, -d.high)).collect();
        for (dx, dy) in [(1, 1), (-1, 1), (-1, -1), (1, -1)] {
            for y in 1..h - 1 {
                let row = if dy == 1 { y } else { h - 1 - y };
                for x in 1..w - 1 {
                    let i = row * w + if dx == 1 { x } else { w - 1 - x };
                    let across = cones[i - 1].max(cones[i + 1]);
                    let along = cones[i - w].max(cones[i + w]);
                    let diagonal = cones[i - w - 1].max(cones[i - w + 1]).max(cones[i + w - 1]).max(cones[i + w + 1]);
                    if across == Vec2::ZERO && along == Vec2::ZERO && diagonal == Vec2::ZERO && cones[i] == Vec2::ZERO {
                        continue;
                    }
                    let reach = |a: f32, b: f32| {
                        let diff = (a - b).abs();
                        if diff >= rise { a.max(b) - rise } else { 0.5 * (a + b - (2.0 * rise * rise - diff * diff).sqrt()) }
                    };
                    let at = Vec2::new(reach(across.x, along.x), reach(across.y, along.y));
                    cones[i] = cones[i].max(at).max(diagonal - rise * std::f32::consts::SQRT_2);
                }
            }
        }
        // Both envelopes obey the slope. Mix them in the proportion that conserves volume.
        let mut above = 0.0f64;
        let mut below = 0.0f64;
        for (d, c) in self.rows.iter().zip(&cones) {
            above += f64::from(c.x - d.high);
            below += f64::from(d.high + c.y);
        }
        if above + below <= 0.0 {
            return;
        }
        let share = (below / (above + below)) as f32;
        for (d, c) in self.rows.iter_mut().zip(&cones) {
            if c.x > -c.y {
                d.high = (c.x + c.y) * share - c.y;
            }
        }
        if loose {
            // Round the breaks where banks meet, with simultaneous symmetric exchanges.
            let mut delta = vec![0.0; self.rows.len()];
            for _ in 0..3 {
                for i in w + 1..self.rows.len() - w - 1 {
                    if cones[i].x <= -cones[i].y {
                        continue;
                    }
                    for j in [i - 1, i + 1, i - w, i + w] {
                        let shift = (self.rows[i].high - self.rows[j].high) * 0.1;
                        delta[i] -= shift;
                        delta[j] += shift;
                    }
                }
                for (d, change) in self.rows.iter_mut().zip(&mut delta) {
                    d.high += *change;
                    *change = 0.0;
                }
            }
            self.settle(rise, false);
        }
    }
}

// Interpolate with a horizontal tangent at the corners. Every scale has its own angle
// and origin in metres, so the clods stay put when the grid or contact turns.
fn noise(p: Vec2) -> f32 {
    let floor = p.floor();
    let node = floor.as_ivec2();
    let f = p - floor;
    let x = smooth(f.x);
    let sample = |i: i32, j: i32| {
        let seed = (node.x.wrapping_add(i) as u32).wrapping_mul(0x9e3779b9) ^ (node.y.wrapping_add(j) as u32).wrapping_mul(0x85ebca6b);
        let n = (seed ^ seed >> 16).wrapping_mul(0x7feb352d);
        2.0 * n as f32 / u32::MAX as f32 - 1.0
    };
    let row = |j| sample(0, j) * (1.0 - x) + sample(1, j) * x;
    let y = smooth(f.y);
    row(0) * (1.0 - y) + row(1) * y
}

struct Relief {
    outline: f32,
    clod: f32,
    fine: f32,
}

impl Relief {
    fn at(world: Vec2, grain: f32) -> Self {
        let outline = noise(Vec2::new(0.8, -0.6).rotate(world) / 0.04 + Vec2::new(3.45, 7.18));
        // Warp each smaller lattice with the previous one so the cracks do not line up in rows.
        let clod = noise(Vec2::new(0.6, 0.8).rotate(world) / 0.012 + Vec2::new(0.37 + 0.73 * outline, 5.93 - 0.48 * outline));
        let fine = noise(Vec2::new(0.96, 0.28).rotate(world) / grain + Vec2::new(8.7 - 0.52 * clod, 1.28 + 0.38 * clod));
        Self { outline, clod, fine }
    }
}

pub(super) fn press(dents: &mut Dents, ground: &Ground, contact: &Contact, share: f32) {
    if super::stroke(contact) || super::rests(ground, contact) {
        cut(dents, ground, contact, smooth(share));
        return;
    }
    // Loose banks slide back under a sustained load. Let the load press again as they
    // settle, even when a caller sends the whole stretch at once.
    if contact.comes == Some(0.0) && ground.sticks == 0.0 && contact.seconds > 1.0 / 120.0 {
        let steps = (contact.seconds * 120.0).ceil().min(16.0);
        let slip = contact.slip / steps;
        for i in 0..steps as usize {
            let part = (share * steps - i as f32).clamp(0.0, 1.0);
            if part == 0.0 {
                break;
            }
            let at = contact.at + slip * i as f32;
            cut(dents, ground, &Contact { at, slip, ..*contact }, part);
        }
    } else {
        cut(dents, ground, contact, share);
    }
}

fn cut(dents: &mut Dents, ground: &Ground, contact: &Contact, share: f32) {
    let measured = super::stroke(contact);
    let cell = dents.cell;
    let depth = sinks(ground, contact) * share.clamp(0.0, 1.0);
    if depth <= 0.0 && (dents.tiles.is_empty() || !super::rests(ground, contact)) {
        return;
    }
    let measured = measured || depth == 0.0;
    // A point between samples still displaces material. Spread a sub-cell print over the nearest
    // samples, reducing its depth in proportion so its volume does not grow with the cell.
    let half = contact.print.half.max(Vec2::splat(cell));
    let depth = depth * (contact.print.half / half).element_product();
    let axis = Vec2::from_angle(contact.print.yaw);
    let extent = axis.abs() * half.x + axis.perp().abs() * half.y;
    let start = contact.at.truncate();
    let path = contact.slip.truncate() * share;
    let end = start + path;
    let local = |v: Vec2| Vec2::new(axis.dot(v), axis.perp_dot(v));
    let slide = local(path);
    let sideways = slide.perp().normalize_or_zero();
    let travel = slide / half;
    let along = travel / travel.length_squared().max(f32::MIN_POSITIVE);
    let push = path / (path.length() + half.min_element());
    let grain = ground.grain.min(half.min_element() * 0.35);
    let sticks = ground.sticks;
    let slope = ground.slope.to_radians().tan();
    let loose = 1.0 - sticks;
    let spring = (ground.packs * sticks).powi(4);
    let rough = (depth * 0.23).min(grain) * (1.0 - spring);
    let crumble = ground.packs * loose;
    let variation = (0.12 + 0.65 * sticks + 0.5 * crumble).min(1.0);
    let width = half.min_element();
    let wall = (depth * 0.55 * spring + width * 0.09 + grain * 0.6).max(cell);
    let band =
        (width * (0.46 + 0.55 * sticks * (1.0 - ground.packs)) + 0.65 * depth * (1.0 - ground.packs) + grain * 3.0 + loose.powi(3) * depth.min(width) * 1.6)
            .max(3.0 * cell);
    // Let banks begin outside the solid. A bank of cohesionless material needs
    // enough run to fall to the level of the pressed floor at its angle of repose.
    // A wall that crumbles does so on both sides of its middle, and half of that has to stay beside the solid as well.
    // Only for a measured stroke: a load that finds its own depth would land on what slid under it.
    let crumbles = ground.crumbles.filter(|_| measured);
    let steepest = crumbles.map_or(f32::INFINITY, |it| it.to_radians().tan());
    let rise = cell * (slope * 0.98 + ground.loose * sticks / (2.0 * ground.grain)).min(steepest);
    let runs = if sticks == 0.0 { depth / slope } else { 0.5 * depth / steepest };
    let apron = if measured { cell * 1.5 + wall * 0.5 + rough + runs } else { 0.0 };
    let pad = extent + apron + wall + band * 1.35 + rough * 2.0 + cell * (5.0 + (depth / rise).ceil());
    let mut patch = Patch::new(((start.min(end) - pad) / cell).floor().as_ivec2(), ((start.max(end) + pad) / cell).ceil().as_ivec2());
    patch.transfer(dents, false);
    // Squares of a centimetre are too coarse for clods. They would stand there as teeth, and the picture shows crumbs by itself.
    let clods = if crumbles.is_some() { 1.0 - smooth((cell - 0.005) / 0.004) } else { 1.0 };
    let mut rim = Vec::new();
    let mut weight = 0.0;
    let mut displaced = 0.0;
    for (i, d) in patch.rows.iter_mut().enumerate() {
        let at = patch.start + IVec2::new((i % patch.width) as i32, (i / patch.width) as i32);
        let world = at.as_vec2() * cell;
        let p = local(world - start) / half;
        let t = p.dot(along).clamp(0.0, 1.0);
        let offset = p - travel * t;
        let edge = if contact.print.oval {
            let r = offset.length();
            if r <= 1.0 { (r - 1.0) * half.min_element() } else { (1.0 - 1.0 / r) * (offset * half).length() }
        } else {
            // A sliding rectangle sweeps out a hexagon. Its sides face the two local axes
            // and the normal to the slide, so a diagonal scrape keeps all four corners.
            let here = p * half;
            let q = (here - 0.5 * slide).abs() - 0.5 * slide.abs() - half;
            let side = sideways.dot(here).abs() - sideways.abs().dot(half);
            let edge = q.max(Vec2::ZERO).length() + q.max_element().min(0.0);
            if slide == Vec2::ZERO { edge } else { edge.max(side) }
        };
        let edge = edge - apron;
        if edge > band * 1.35 + wall + rough * 2.0 {
            continue;
        }
        let n = Relief::at(world, ground.grain);
        let n = Relief { clod: n.clod * clods, fine: n.fine * clods, ..n };
        let gap = edge + rough * (0.5 + 0.25 * sticks + 1.3 * crumble) * (n.outline + 0.7 * n.clod + 0.25 * n.fine);
        let cover = smooth(0.5 - gap / wall);
        if cover > 0.0 {
            // Compaction muffles detail. The broken inner wall sheds crumbs onto the floor.
            let edge_fall = smooth(1.0 + (gap + 0.5 * wall) / (3.0 * grain + depth * (0.10 + 0.5 * crumble)));
            let crumbs = (n.clod + 0.5 * n.fine + 0.1).max(0.0) * edge_fall * (0.22 + 0.16 * sticks + 2.6 * crumble);
            let texture = (0.12 * n.outline + 0.16 * n.clod + 0.075 * n.fine) * (1.0 - ground.packs * depth / ground.loose);
            let floor = if measured {
                let incline = contact.normal.truncate().dot(world - start) / contact.normal.z;
                // Lumps of a wall that crumbles lie at its foot, beside what pressed there.
                let lump = if crumbles.is_some() && edge > -apron { (n.outline - 0.15).max(0.0) * (0.45 * depth).min(0.022) } else { 0.0 };
                (depth + share * incline - lump).clamp(0.0, ground.loose)
            } else {
                (depth - rough * (texture + crumbs * 1.8)).clamp(0.0, ground.loose)
            };
            let surface = d.high.min(0.0) + d.high.max(0.0) * share * cover;
            let room = ground.loose * (1.0 - d.packed) / ground.packs.max(f32::MIN_POSITIVE);
            let cut = if measured {
                (floor + d.high).max(0.0) * cover
            } else {
                ((floor * cover + surface).max(0.0) * (1.0 - d.packed)).min(room).min((ground.loose + d.high).max(0.0))
            };
            d.high -= cut;
            d.packed = (d.packed + cut * ground.packs / ground.loose).min(1.0);
            displaced += cut;
        } else {
            // A steep inner break, a ragged crest and a thin apron. A slide piles up more on the leading side.
            let fraction = (gap - wall * 0.5) / (band * (1.0 + (0.27 * n.outline + 0.04 * n.clod) * variation));
            if fraction < 1.0 {
                let out = (world - start - path * t).normalize_or_zero();
                let crest = smooth(fraction / (0.08 + 0.18 * loose)) * (1.0 - fraction).powi(3);
                let apron = loose * 0.18 * smooth(fraction * 6.0) * (1.0 - fraction).powi(2);
                let ragged = (1.0 - fraction).powi(2) * (0.8 * n.clod + 0.34 * n.fine);
                let lump = 1.0 + variation * (n.outline + ragged);
                let w = (crest * lump.max(0.04) + apron) * (1.0 + push.dot(out)) * (1.0 - 0.9 * d.packed);
                let peak = (depth * 0.68 + grain * 0.5) * (1.0 + variation * (0.39 * ragged + 0.29 * n.outline));
                let room = peak / (1.0 + d.high.max(0.0) / peak);
                weight += w;
                rim.push((i, w, room));
            }
        }
    }
    if displaced == 0.0 {
        return;
    }
    let lifted = displaced * (1.0 - ground.packs) * (1.0 - ground.throws);
    // A long scrape can push more into the crest than can stand there. Spread the excess
    // over the apron before letting it slide, keeping the clods and the full volume.
    for _ in 0..3 {
        let scale = lifted / weight;
        weight = 0.0;
        for (_, w, room) in &mut rim {
            let ratio = *w * scale / *room;
            *w /= (1.0 + ratio * ratio).sqrt();
            weight += *w;
        }
    }
    for (i, w, _) in rim {
        patch.rows[i].high += lifted * w / weight;
    }
    if ground.sticks < 1.0 {
        patch.settle(rise, ground.sticks == 0.0 || crumbles.is_some());
    }
    patch.transfer(dents, true);
}
