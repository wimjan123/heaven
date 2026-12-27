//! How a flared skirt falls below the seat. The side seams should not carry all its extra cloth.

use super::piece::Piece;
use glam::{Vec2, Vec3};

pub fn spread(piece: &Piece, points: &mut [Vec3]) {
    if piece.about.kind_of == "top" {
        return;
    }
    let Some((rest, _)) = &piece.cage else { return };
    let flat = piece.file.get::<[f32; 2]>("p0_pattern").unwrap_or_default();
    let width = flat.iter().take_while(|p| p[1] == flat[0][1]).count();
    distribute(rest, width, points, &piece.shell.arm);
}

/// The folds belong to the visible cloth. Keep the cage that cleared her legs in the walks.
fn distribute(rest: &[Vec3], width: usize, points: &mut [Vec3], sleeves: &[bool]) {
    if width < 4 || rest.len() < width * 3 {
        return;
    }
    // Read the cut on the base, whose seat is about 21 cm below the waist.
    // A duplicated column at a vent follows the complete rows.
    let rows = rest.chunks_exact(width);
    let extent = |row: &[Vec3]| row.iter().map(|p| p.x.abs()).fold(0.0, f32::max);
    let target = rest[0].z - 0.21;
    let Some(seat) = rows.clone().min_by(|a, b| (a[0].z - target).abs().total_cmp(&(b[0].z - target).abs())) else { return };
    let Some(bottom) = rows.last() else { return };
    let extra = extent(bottom) - extent(seat);
    if extra < 0.003 {
        return;
    }

    let cloth = |i: usize| !sleeves[i];
    let hem = points.iter().enumerate().filter(|(i, _)| cloth(*i)).map(|(_, p)| p.z).fold(f32::MAX, f32::min);
    let from = hem + seat[0].z - bottom[0].z;
    if from - hem < 0.10 {
        return;
    }
    // Measure the fitted cloth in horizontal slices. Keep its average radius,
    // distributing the flare around the seat instead of leaving a point at either seam.
    let mut slices = Vec::new();
    for row in 0..=8 {
        let z = from + (hem - from) * row as f32 / 8.0;
        let mut low = Vec2::splat(f32::MAX);
        let mut top = -low;
        for (i, p) in points.iter().enumerate() {
            if cloth(i) && (p.z - z).abs() <= 0.065 {
                low = low.min(p.truncate());
                top = top.max(p.truncate());
            }
        }
        if (top - low).min_element() < 0.10 {
            return;
        }
        let middle = (low + top) * 0.5;
        let mut radius = 0.0;
        let mut count = 0;
        for (i, p) in points.iter().enumerate() {
            if cloth(i) && (p.z - z).abs() <= 0.065 {
                radius += p.truncate().distance(middle);
                count += 1;
            }
        }
        slices.push(middle.extend(radius / count as f32));
    }
    let along = |p: &Vec3| ((from - p.z) / (from - hem)).clamp(0.0, 1.0);
    // Fade in over the first 12 mm of flare. About one fold per palm of cloth
    // keeps the valleys broad enough for the triangles of a drawn skirt.
    let fullness = (extra / 0.012).min(1.0);
    let depth = (extra * 0.8).min(0.014);
    for (i, p) in points.iter_mut().enumerate() {
        if !cloth(i) || p.z >= from {
            continue;
        }
        let t = along(p);
        let at = (t * 8.0).floor().min(7.0) as usize;
        let u = t * 8.0 - at as f32;
        let slice = slices[at].lerp(slices[at + 1], u);
        let r = slice.z;
        let delta = p.truncate() - slice.truncate();
        let a = delta.x.atan2(-delta.y);
        let fold = depth * (11.0 * a + 0.45 * (3.0 * a).sin() + 0.4 * t).cos();
        let wanted = r - 0.012 * (2.0 * a).cos() + fold;
        let share = fullness * t * (2.0 - t);
        *p += (delta.normalize_or_zero() * ((wanted - delta.length()) * share * 0.88)).extend(0.0);
    }
}

/// A vent opens along its own seam. The two sides can pass the centre in a wrap,
/// so identify each edge from the panel behind it before fitting it.
#[derive(Clone, Copy)]
pub struct Vent {
    pub out: Vec2,
    pub length: f32,
    pub overlap: f32,
}

impl Vent {
    pub fn of(piece: &Piece) -> Option<Self> {
        let [x, y, length, overlap]: [f32; 4] = piece.file.get::<f32>("vent").ok()?.try_into().ok()?;
        Some(Self { out: Vec2::new(x, y), length, overlap })
    }

    /// Keep a stitch on its own side even when it passes the centre. On a side seam
    /// the two panels run in opposite directions on the flat pattern.
    pub fn sides(&self, piece: &Piece) -> Vec<f32> {
        let mut sides = vec![0.0; piece.shell.points.len()];
        for &face in &piece.triangles {
            let [a, b, c] = face.map(|i| piece.grain[i as usize]);
            let front = (b - a).perp_dot(c - a);
            for i in face.map(|k| k as usize) {
                if let Ok(spot) = piece.of[i] {
                    sides[spot as usize] += if self.out.x == 0.0 { -self.out.y * piece.grain[i].x } else { -front };
                }
            }
        }
        sides
    }

    pub fn lap(&self, piece: &Piece, points: &mut [Vec3]) {
        if self.overlap == 0.0 {
            return;
        }
        let hem = points.iter().map(|p| p.z).fold(f32::MAX, f32::min);
        for (p, side) in points.iter_mut().zip(self.sides(piece)) {
            if p.z >= hem + self.length || p.truncate().dot(self.out) < 0.0 {
                continue;
            }
            let t = ((hem + self.length - p.z) / self.length).clamp(0.0, 1.0);
            let across = self.out.perp();
            let which = side.signum();
            let radius = p.truncate().length();
            let a = p.truncate().dot(across).atan2(p.truncate().dot(self.out));
            // Ease the extra length into the whole quarter of the skirt. The outer
            // facing sits clear of the inner one by the thickness of two folded hems.
            let weight = t * (2.0 - t) * a.cos().max(0.0);
            let turn = weight * which * (self.overlap * 0.5 + 0.01) / radius.max(0.01);
            let (s, c) = (a - turn).sin_cos();
            let out = self.out * c + across * s;
            *p = (out * (radius + which * 0.005 * weight)).extend(p.z);
        }
    }
}

#[test]
fn flare_reaches_the_front_but_a_pencil_skirt_keeps_its_cut() {
    let rows = |flare: f32| {
        (0..=9)
            .flat_map(|row| {
                (0..24).map(move |k| {
                    let a = k as f32 * std::f32::consts::TAU / 24.0;
                    let excess = (row as f32 - 3.0).max(0.0) * flare;
                    Vec3::new((0.18 + excess) * a.sin(), -0.15 * a.cos(), 1.06 - row as f32 * 0.07)
                })
            })
            .collect::<Vec<_>>()
    };
    for (flare, wide) in [(-0.005, false), (0.01, true)] {
        let rest = rows(flare);
        let mut points = rest.clone();
        distribute(&rest, 24, &mut points, &vec![false; rest.len()]);
        assert_eq!(&points[..72], &rest[..72]);
        if wide {
            assert!(points[216].y < rest[216].y - 0.01);
            assert!(points[222].x < rest[222].x - 0.01);
            assert!(points[228].y > rest[228].y);
        } else {
            assert_eq!(points, rest);
        }
    }
}
