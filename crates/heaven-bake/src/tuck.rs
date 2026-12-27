//! Skin that lies under clothes gives way, so that it never comes through them.
//!
//! The clothes of our own garments bring a body that was cut to fit. Those of everybody else lie over a whole body, a few
//! millimetres away from it, and with every step a thigh came out through the shorts.

use std::collections::HashMap;

use glam::Vec3;
use rayon::prelude::*;

use crate::{cloth::Body, hair::Skin};

/// How far under a piece of clothing skin still belongs to it, and how far it may already stand through it, in metres.
const UNDER: f32 = 0.03;
const THROUGH: f32 = 0.008;
/// So close to a hem skin stays where it is, and from the second number on it gives way entirely.
const HEM: [f32; 2] = [0.004, 0.03];

/// How much each point of the body gives way, from 0 to 255. `over` is what somebody wears, without what one can look through.
pub fn tuck(body: &Body, over: Vec<Body>) -> Vec<u8> {
    let mesh = Edges::of(body);
    // A body that ends anywhere else than at the neck was cut to fit what it wears, and stays as it was approved.
    let neck = body.points.iter().map(|at| at.z).fold(f32::MIN, f32::max) - 0.25;
    if mesh.ends.iter().any(|at| body.points[*at as usize].z < neck) {
        return vec![0; body.points.len()];
    }
    let normals = normals(body);
    let clothes: Vec<Skin> = over.into_iter().map(|it| Skin::new(it, |_| true)).collect();
    let mut covered: Vec<bool> = body
        .points
        .par_iter()
        .zip(&normals)
        .map(|(at, normal)| {
            clothes.iter().any(|cloth| {
                let Some(on) = cloth.closest(*at) else { return false };
                let away = on - *at;
                // Straight above the skin. Beside a hem the closest cloth lies to the side.
                let out = away.dot(*normal);
                (out > 0.0 && out < UNDER || out <= 0.0 && out > -THROUGH) && away.length_squared() < (out * out * 1.7).max(1e-6)
            })
        })
        .collect();
    islands(mesh, &mut covered);
    let bare: Vec<Vec3> = body.points.iter().zip(&covered).filter(|(_, covered)| !**covered).map(|(at, _)| *at).collect();
    body.points
        .par_iter()
        .zip(&covered)
        .map(|(at, covered)| {
            if !covered {
                return 0;
            }
            let hem = bare.iter().map(|it| it.distance_squared(*at)).fold(f32::INFINITY, f32::min).sqrt();
            let share = ((hem - HEM[0]) / (HEM[1] - HEM[0])).clamp(0.0, 1.0);
            (share * 255.0).round() as u8
        })
        .collect()
}

/// The edges of a mesh. Points on a seam of the texture stand twice in it, and count as one here.
struct Edges {
    /// The first point in the same place, for each.
    same: Vec<u32>,
    all: Vec<(u32, u32)>,
    /// Points where the mesh ends.
    ends: Vec<u32>,
}

impl Edges {
    fn of(body: &Body) -> Self {
        let mut places = HashMap::new();
        let same: Vec<u32> = body.points.iter().enumerate().map(|(index, at)| *places.entry((*at * 1e5).round().as_ivec3()).or_insert(index as u32)).collect();
        let mut edges = HashMap::<(u32, u32), u32>::new();
        for corners in &body.triangles {
            let corners = corners.map(|it| same[it as usize]);
            for (a, b) in [(0, 1), (1, 2), (2, 0)].map(|(a, b)| (corners[a], corners[b])) {
                *edges.entry((a.min(b), a.max(b))).or_default() += 1;
            }
        }
        let ends = edges.iter().filter(|(_, count)| **count == 1).flat_map(|(edge, _)| [edge.0, edge.1]).collect();
        Self { same, all: edges.into_keys().collect(), ends }
    }
}

/// Under an arm a shirt hangs too loosely to lie over the skin. Bare skin that has covered skin all around it is covered as well.
/// Hands, legs and the neck are no islands: they are large, or end where the mesh does.
fn islands(mesh: Edges, covered: &mut [bool]) {
    let mut above = mesh.same;
    fn top(above: &mut [u32], mut at: u32) -> u32 {
        while above[at as usize] != at {
            above[at as usize] = above[above[at as usize] as usize];
            at = above[at as usize];
        }
        at
    }
    for (a, b) in mesh.all.into_iter().filter(|(a, b)| !covered[*a as usize] && !covered[*b as usize]) {
        let (a, b) = (top(&mut above, a), top(&mut above, b));
        above[a as usize] = b;
    }
    let mut sizes = vec![0u32; above.len()];
    let tops: Vec<u32> = (0..above.len() as u32).map(|at| top(&mut above, at)).collect();
    tops.iter().zip(covered.iter()).filter(|(_, covered)| !**covered).for_each(|(top, _)| sizes[*top as usize] += 1);
    for end in mesh.ends.into_iter().filter(|end| !covered[*end as usize]) {
        sizes[tops[end as usize] as usize] = u32::MAX;
    }
    let small = covered.len() as u32 / 40;
    covered.iter_mut().zip(tops).for_each(|(covered, top)| *covered |= sizes[top as usize] < small);
}

fn normals(body: &Body) -> Vec<Vec3> {
    let mut out = vec![Vec3::ZERO; body.points.len()];
    for corners in &body.triangles {
        let [a, b, c] = corners.map(|it| body.points[it as usize]);
        let normal = (b - a).cross(c - a);
        corners.iter().for_each(|it| out[*it as usize] += normal);
    }
    out.into_iter().map(Vec3::normalize_or_zero).collect()
}
