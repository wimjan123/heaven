//! How much a simpler shape really differs. The simplifier only counts how far a surface moves along its normal, so to it a letter that
//! loses half its shape against the board behind it, or a corner that is cut off flat, is hardly a change.

use std::collections::HashMap;

use glam::Vec3;

/// A triangle with what makes searching quick.
struct Face {
    corners: [Vec3; 3],
    middle: Vec3,
    radius: f32,
}

impl Face {
    fn new(corners: [Vec3; 3]) -> Self {
        let middle = (corners[0] + corners[1] + corners[2]) / 3.0;
        Self { corners, middle, radius: corners.iter().map(|it| it.distance(middle)).fold(0.0, f32::max) }
    }

    fn area(&self) -> f32 {
        let [a, b, c] = self.corners;
        (b - a).cross(c - a).length() / 2.0
    }

    fn away(&self, at: Vec3) -> f32 {
        let [a, b, c] = self.corners;
        let way = (b - a).cross(c - a);
        if way.length_squared() > 0.0 && [(a, b), (b, c), (c, a)].iter().all(|(a, b)| (*b - *a).cross(at - *a).dot(way) >= 0.0) {
            return (at - a).dot(way.normalize()).abs();
        }
        let edge = |a: Vec3, b: Vec3| at.distance(a + (b - a) * ((at - a).dot(b - a) / (b - a).length_squared().max(1e-20)).clamp(0.0, 1.0));
        edge(a, b).min(edge(b, c)).min(edge(c, a))
    }
}

/// How far a spot is from the nearest face, and no further than `most`.
fn nearest(at: Vec3, faces: &[Face], most: f32) -> f32 {
    faces.iter().fold(most, |best, face| if at.distance(face.middle) - face.radius < best { best.min(face.away(at)) } else { best })
}

/// How wide something is, whichever way it lies. What is narrower than a dot of the picture may go.
fn width(faces: &[&Face]) -> f32 {
    let corners = || faces.iter().flat_map(|it| it.corners);
    let (low, high) = corners().fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(low, high), at| (low.min(at), high.max(at)));
    let long = low.distance(high);
    if long > 0.0 { (faces.iter().map(|it| it.area()).sum::<f32>() / long).min(long) } else { 0.0 }
}

/// Faces that hang together, each with the number of its piece.
fn pieces(faces: &[Face]) -> Vec<usize> {
    fn root(piece: &mut [usize], mut it: usize) -> usize {
        while piece[it] != it {
            piece[it] = piece[piece[it]];
            it = piece[it];
        }
        it
    }
    let mut piece: Vec<usize> = (0..faces.len()).collect();
    let mut first: HashMap<[u32; 3], usize> = HashMap::new();
    for (index, face) in faces.iter().enumerate() {
        for corner in face.corners {
            let other = *first.entry(super::place(corner)).or_insert(index);
            let (a, b) = (root(&mut piece, index), root(&mut piece, other));
            piece[a.max(b)] = a.min(b);
        }
    }
    (0..faces.len()).map(|it| root(&mut piece, it)).collect()
}

/// The largest difference between a shape and a simpler one, in metres. Both are three points for each triangle, all of one material.
pub fn lost(before: &[[Vec3; 3]], after: &[[Vec3; 3]]) -> f32 {
    let faces = |it: &[[Vec3; 3]]| -> Vec<Face> { it.iter().map(|it| Face::new(*it)).collect() };
    let (before, after) = (faces(before), faces(after));
    let kept: std::collections::HashSet<[u32; 3]> = after.iter().flat_map(|it| it.corners.map(super::place)).collect();
    let mut worst = 0.0f32;
    // What went away, by piece.
    let mut whole: HashMap<usize, Vec<&Face>> = HashMap::new();
    for (face, piece) in before.iter().zip(pieces(&before)) {
        whole.entry(piece).or_default().push(face);
    }
    for piece in whole.values() {
        let wide = width(piece);
        if wide > worst {
            let gone = piece.iter().flat_map(|it| it.corners).filter(|it| !kept.contains(&super::place(*it)));
            worst = gone.map(|at| nearest(at, &after, wide)).fold(worst, f32::max);
        }
    }
    // What came instead, across a gap for instance.
    for face in &after {
        let wide = width(&[face]);
        if wide > worst {
            worst = worst.max(nearest(face.middle, &before, wide));
        }
    }
    worst
}

#[cfg(test)]
mod tests {
    use super::*;

    fn square(at: Vec3, size: f32) -> [[Vec3; 3]; 2] {
        let [a, b, c, d] = [Vec3::ZERO, Vec3::X, Vec3::X + Vec3::Y, Vec3::Y].map(|it| at + it * size);
        [[a, b, c], [a, c, d]]
    }

    #[test]
    fn a_corner_that_goes_counts_and_a_speck_only_for_its_size() {
        let board = square(Vec3::ZERO, 1.0);
        assert_eq!(lost(&board, &board), 0.0);
        let corner = lost(&board, &board[..1]);
        assert!((corner - 0.5f32.sqrt()).abs() < 1e-3, "{corner} from the corner to the edge that is left");
        let speck = [&board[..], &square(Vec3::splat(9.0), 0.01)].concat();
        assert!(lost(&speck, &board) < 0.011, "it is far from everything else, and small");
        assert!(lost(&board, &speck) < 0.011);
    }
}
