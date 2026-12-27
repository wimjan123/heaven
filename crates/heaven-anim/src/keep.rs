//! Cloth that stays outside the skin it lies on, as shaders/keep.slang does it on the card. For whoever measures clothes without one.

use glam::Vec3;

/// The same numbers as in the shader.
const WIDE: f32 = 0.022;
const NEAR: f32 = 0.10;
const FAR: f32 = 0.18;
const LOWEST: f32 = -0.1;

/// One row for each point of cloth: its anchor, eight points of skin that count from the end of the cloth, and how far from them
/// it stays. `points` and `ways` are all points of the shape after the bones and the solver moved them.
pub fn keep(rows: &[[u32; 6]], points: &mut [Vec3], ways: &[Vec3]) {
    let moved: Vec<Vec3> = rows
        .iter()
        .map(|[anchor, pairs @ .., least]| {
            if anchor & 0x80000000 != 0 {
                return Vec3::ZERO;
            }
            let at = points[*anchor as usize];
            let skin: [usize; 8] = std::array::from_fn(|k| rows.len() + (pairs[k / 2] >> (16 * (k % 2)) & 0xffff) as usize);
            let near = skin.iter().map(|k| points[*k].distance_squared(at)).fold(f32::MAX, f32::min);
            let (mut middle, mut way, mut sum) = (Vec3::ZERO, Vec3::ZERO, 0.0);
            for k in skin {
                let weight = ((near - points[k].distance_squared(at)) / (2.0 * WIDE * WIDE)).exp();
                (middle, way, sum) = (middle + points[k] * weight, way + ways[k] * weight, sum + weight);
            }
            // Between two legs their skins look at each other, and there is no way out of both.
            let soft = |from: f32, to: f32, at: f32| {
                let t = ((at - from) / (to - from)).clamp(0.0, 1.0);
                t * t * (3.0 - 2.0 * t)
            };
            let share = soft(FAR, NEAR, near.sqrt()) * soft(0.55, 0.85, way.length() / sum);
            let way = way.normalize_or_zero();
            let more = LOWEST + (least & 0xffff) as f32 * 1e-5 - (at - middle / sum).dot(way);
            // After the cloth has swung away, the leg it was sewn over can be on the other
            // side. The cage already handled that step. Only correct the surface between its points.
            let push = more.max(0.0) * share;
            let limit = least >> 16;
            way * if limit == 0 { push } else { push.min(limit as f32 * 1e-5) }
        })
        .collect();
    points.iter_mut().zip(moved).for_each(|(at, more)| *at += more);
    // The high bit marks a seam. Each of its three anchors is a cloth point, never
    // another seam. Its height is measured along the moving face normal in metres.
    for (i, &[a, b, c, u, v, h]) in rows.iter().enumerate().filter(|(_, row)| row[0] & 0x80000000 != 0) {
        let [p, q, r] = [a & 0x7fffffff, b, c].map(|k| points[k as usize]);
        let out = (q - p).cross(r - p).normalize_or_zero();
        points[i] = p + (q - p) * f32::from_bits(u) + (r - p) * f32::from_bits(v) + out * f32::from_bits(h);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_seam_follows_the_face_between_three_moving_stitches() {
        let mut points = [Vec3::ZERO; 12];
        points[1] = Vec3::Y;
        points[2] = Vec3::Z;
        let rows = [[0; 6], [1, 0, 0, 0, 0, 0], [2, 0, 0, 0, 0, 0], [0x80000000, 1, 2, 0.3f32.to_bits(), 0.2f32.to_bits(), 0.002f32.to_bits()]];
        keep(&rows, &mut points, &[Vec3::Z; 12]);
        assert!(points[3].distance(Vec3::new(0.002, 0.3, 0.2)) < 1e-6);
    }

    #[test]
    fn a_leg_that_changed_sides_cannot_pull_the_hem_through_the_skirt() {
        let mut points = [Vec3::ZERO; 10];
        points[0] = -Vec3::Z * 0.09;
        points[1] = points[0] + Vec3::X * 0.005;
        let row = [0, 0, 0, 0, 0, 10000 | 800 << 16];
        keep(&[row, row], &mut points, &[Vec3::Z; 10]);
        assert!((points[0].z + 0.082).abs() < 1e-6);
        assert_eq!(points[0].z, points[1].z);
    }

    #[test]
    fn cloth_inside_the_skin_comes_out_and_the_rest_stays() {
        // Eight points of a flat skin, one point of cloth below them, one above and a button that goes along with the first.
        let skin: Vec<Vec3> = (0..8).map(|k| Vec3::new((k % 4) as f32 * 0.015, (k / 4) as f32 * 0.015, 0.0)).collect();
        let least = ((0.003 - LOWEST) * 1e5) as u32;
        let row = |anchor| [anchor, 1 << 16, 2 | 3 << 16, 4 | 5 << 16, 6 | 7 << 16, least];
        let mut points = vec![Vec3::new(0.02, 0.01, -0.01), Vec3::new(0.02, 0.01, 0.02), Vec3::new(0.02, 0.01, -0.008)];
        points.extend(&skin);
        let was = points.clone();
        keep(&[row(0), row(1), row(0)], &mut points, &[Vec3::Z; 11]);
        assert!((points[0].z - 0.003).abs() < 2e-5);
        assert_eq!(points[1], was[1]);
        assert!((points[2].z - points[0].z - 0.002).abs() < 1e-6, "a button keeps its place on the cloth");
        assert_eq!(points[3..], was[3..]);
    }
}
