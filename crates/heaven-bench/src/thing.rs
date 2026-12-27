//! Props to look at, out of the hulls on their sheet. Edges are a little round, because a sharp edge catches no light.

use glam::{Quat, Vec3};
use heaven_anim::Place;
use heaven_asset::prop::{Hull, JointId, Prop};

use crate::{field::Net, figure::turn_out};

/// Everything of a prop that moves as one: the prop itself, a part on a joint, or a piece of something limp.
pub struct Part {
    pub joint: Option<JointId>,
    /// By its number in [`Prop::pieces`].
    pub piece: Option<usize>,
    pub net: Net,
}

pub fn parts(prop: &Prop) -> Vec<Part> {
    if prop.is_limp() {
        // The hull of a piece has the middle of that piece as its zero.
        let piece = |(index, it): (usize, &heaven_asset::prop::Piece)| {
            let mut net = hull(&it.hull);
            net.points.iter_mut().for_each(|at| *at += it.middle);
            Part { joint: None, piece: Some(index), net }
        };
        return prop.pieces().iter().enumerate().map(piece).collect();
    }
    let mut out: Vec<Part> = Vec::new();
    for (solid, joint) in prop.solids() {
        let mut net = hull(&solid.hull);
        for (at, out) in net.points.iter_mut().zip(&mut net.normals) {
            (*at, *out) = (solid.at + solid.turn * *at, solid.turn * *out);
        }
        match out.iter_mut().find(|it| it.joint == *joint) {
            Some(part) => part.net.add(&net),
            None => out.push(Part { joint: *joint, piece: None, net }),
        }
    }
    out
}

/// Cubic metres that its shapes take, for telling steel from paper.
pub fn volume(prop: &Prop) -> f32 {
    let of = |hull: &Hull| match hull {
        Hull::Box(half) => 8.0 * half.element_product(),
        Hull::Round(radius, half) => std::f32::consts::TAU * radius * radius * half,
        Hull::Pill(radius, half) => std::f32::consts::TAU * radius * radius * (half + radius * 2.0 / 3.0),
        Hull::Ball(radius) => 4.19 * radius.powi(3),
        Hull::Tight(_) => 4.0 * hull.half().element_product(),
    };
    if prop.is_limp() { prop.pieces().iter().map(|it| of(&it.hull)).sum() } else { prop.solids().iter().map(|it| of(&it.0.hull)).sum() }
}

/// The surface of a hull on its own axes.
pub fn hull(hull: &Hull) -> Net {
    let mut net = match hull {
        Hull::Box(half) => boxed(*half),
        Hull::Round(radius, half) => {
            let edge = (radius.min(*half) * 0.25).min(0.0015);
            let bend = |up: f32| (0..=4).map(move |step| (step as f32 / 4.0 * std::f32::consts::FRAC_PI_2, up));
            let mut rows = vec![(0.0, -half, Vec3::NEG_Z)];
            rows.extend(bend(-1.0).map(|(a, up)| (radius - edge + edge * a.sin(), up * (half - edge + edge * a.cos()), Vec3::new(a.sin(), 0.0, up * a.cos()))));
            rows.extend(bend(1.0).map(|(a, up)| (radius - edge + edge * a.cos(), up * (half - edge + edge * a.sin()), Vec3::new(a.cos(), 0.0, up * a.sin()))));
            rows.push((0.0, *half, Vec3::Z));
            lathe(&rows)
        }
        Hull::Pill(radius, half) => {
            // The widest ring is there twice, once for each end. A ball has it once.
            let first = if *half > 0.0 { 10 } else { 11 };
            let rows: Vec<_> = (0..=10)
                .map(|step| (step, -half))
                .chain((first..=20).map(|step| (step, *half)))
                .map(|(step, end)| {
                    let a = (step as f32 / 20.0 - 0.5) * std::f32::consts::PI;
                    (radius * a.cos(), end + radius * a.sin(), Vec3::new(a.cos(), 0.0, a.sin()))
                })
                .collect();
            lathe(&rows)
        }
        Hull::Ball(radius) => return self::hull(&Hull::Pill(*radius, 0.0)),
        Hull::Tight(points) => tight(points),
    };
    turn_out(&mut net);
    net
}

/// Goes around Z with a line of points: how far out, how high, and which way the skin looks there.
fn lathe(rows: &[(f32, f32, Vec3)]) -> Net {
    const AROUND: usize = 48;
    let ring = |(out, up, looks): &(f32, f32, Vec3)| {
        (0..AROUND)
            .map(|step| {
                let turn = Quat::from_rotation_z(step as f32 / AROUND as f32 * std::f32::consts::TAU);
                (turn * Vec3::new(*out, 0.0, *up), turn * *looks)
            })
            .collect()
    };
    Net::rings(&rows.iter().map(ring).collect::<Vec<_>>(), true)
}

fn boxed(half: Vec3) -> Net {
    let edge = (half.min_element() * 0.35).min(0.0014);
    let inner = half - edge;
    // From one side to the other: a round edge, a flat middle, and a round edge.
    let steps: Vec<(f32, f32)> = (0..=3).map(|k| (-1.0, 45.0 - 15.0 * k as f32)).chain((0..=3).map(|k| (1.0, 15.0 * k as f32))).collect();
    let mut net = Net::default();
    for axis in 0..3 {
        for side in [-1.0f32, 1.0] {
            let (out, a, b) = (Vec3::AXES[axis] * side, Vec3::AXES[(axis + 1) % 3], Vec3::AXES[(axis + 2) % 3]);
            let row = |(end_a, lean_a): (f32, f32)| {
                steps
                    .iter()
                    .map(|(end_b, lean_b)| {
                        let looks = (out + a * end_a * lean_a.to_radians().tan() + b * end_b * lean_b.to_radians().tan()).normalize();
                        (inner * (out + a * end_a + b * end_b) + looks * edge, looks)
                    })
                    .collect::<Vec<_>>()
            };
            net.add(&Net::rings(&steps.iter().map(|it| row(*it)).collect::<Vec<_>>(), false));
        }
    }
    net
}

/// The faces of the tightest shape around some points. It tries every plane through three of them, which is fine for the few that a sheet has.
fn tight(points: &[Vec3]) -> Net {
    let mut net = Net::default();
    let mut done: Vec<(Vec3, f32)> = Vec::new();
    let near = points.iter().fold(0.0f32, |most, it| most.max(it.abs().max_element())) * 1e-4;
    for a in 0..points.len() {
        for b in a + 1..points.len() {
            for c in b + 1..points.len() {
                let Some(mut out) = (points[b] - points[a]).cross(points[c] - points[a]).try_normalize() else { continue };
                let mut far = out.dot(points[a]);
                let over = points.iter().map(|it| it.dot(out) - far).fold(f32::MIN, f32::max);
                let under = points.iter().map(|it| it.dot(out) - far).fold(f32::MAX, f32::min);
                if over > near && under < -near {
                    continue;
                }
                if over > near {
                    (out, far) = (-out, -far);
                }
                if done.iter().any(|it| it.0.dot(out) > 0.9999 && (it.1 - far).abs() <= near) {
                    continue;
                }
                done.push((out, far));
                let mut face: Vec<Vec3> = points.iter().copied().filter(|it| (it.dot(out) - far).abs() <= near).collect();
                let middle = face.iter().sum::<Vec3>() / face.len() as f32;
                let (one, two) = out.any_orthonormal_pair();
                let angle = |it: &Vec3| (*it - middle).dot(two).atan2((*it - middle).dot(one));
                face.sort_by(|a, b| angle(a).total_cmp(&angle(b)));
                let many = face.len() as u32;
                net.add(&Net { normals: vec![out; face.len()], points: face, triangles: (1..many - 1).map(|k| [0, k, k + 1]).collect() });
            }
        }
    }
    net
}

/// Where a part stands in the world.
pub fn place(prop: &Prop, pose: &heaven_anim::prop::PropPose, part: &Part) -> Place {
    match part.piece {
        Some(piece) => pose.pieces.get(piece).copied().unwrap_or(pose.place),
        None => pose.part(prop, part.joint),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What a closed mesh holds, by adding up the corners it makes with zero.
    fn holds(net: &Net) -> f32 {
        net.triangles.iter().map(|it| it.map(|k| net.points[k as usize])).map(|[a, b, c]| a.dot(b.cross(c)) / 6.0).sum()
    }

    #[test]
    fn a_limp_thing_that_does_not_bend_looks_like_its_pieces_beside_each_other() {
        let limp = Prop::read(
            r#"{"weight": 0.1, "solids": [{"hull": {"box": [0.01, 0.01, 0.06]}}], "pieces": [
                {"name": "a", "at": [0, 0, 0], "hull": {"box": [0.01, 0.01, 0.02]}, "middle": [0, 0, 0.04], "share": 0.5, "stiff": 1, "damp": 0.1, "bends": 1},
                {"name": "b", "on": "a", "at": [0, 0, 0.02], "hull": {"box": [0.01, 0.01, 0.03]}, "middle": [0, 0, -0.01], "share": 0.5, "stiff": 1, "damp": 0.1, "bends": 1}
            ]}"#,
        )
        .unwrap();
        let high = |part: &Part| part.net.points.iter().fold([f32::MAX, f32::MIN], |[low, high], at| [low.min(at.z), high.max(at.z)]);
        for (part, [low, top]) in parts(&limp).iter().zip([[0.02, 0.06], [-0.04, 0.02]]) {
            let found = high(part);
            assert!((found[0] - low).abs() < 1e-5 && (found[1] - top).abs() < 1e-5, "{found:?}");
        }
    }

    #[test]
    fn every_hull_is_closed_and_as_large_as_it_says() {
        let corners: Vec<Vec3> = (0..8).map(|k| Vec3::new((k & 1) as f32, (k >> 1 & 1) as f32, (k >> 2 & 1) as f32) * 0.1 - 0.05).collect();
        for (it, wanted) in [
            (Hull::Box(Vec3::new(0.05, 0.03, 0.02)), 8.0 * 0.05 * 0.03 * 0.02),
            (Hull::Round(0.02, 0.05), std::f32::consts::PI * 0.0004 * 0.1),
            (Hull::Pill(0.05, 0.2), std::f32::consts::PI * (0.0025 * 0.4 + 4.0 / 3.0 * 0.05f32.powi(3))),
            (Hull::Ball(0.03), 4.0 / 3.0 * std::f32::consts::PI * 0.03f32.powi(3)),
            (Hull::Tight(corners), 0.001),
        ] {
            let net = hull(&it);
            assert!((holds(&net) / wanted - 1.0).abs() < 0.01, "{it:?}: {} is not {wanted}", holds(&net));
            assert!(net.points.iter().all(|at| (at.abs() - it.half()).max_element() < 1e-5));
        }
    }
}
