//! One of the cast by herself before a plain background, whole, for whoever wants to see how she moves and not where she is.

use anyhow::Result;
use glam::{Affine3A, Quat, Vec2, Vec3, Vec4};
use heaven_anim::AHEAD;
use heaven_asset::{
    blob::{Blobs, Writer},
    pack,
};
use heaven_gpu::Gpu;
use heaven_render::{Camera, Curve, Finish, Frame, Lamp, LampKind, MaterialId, Renderer, ShapeId, Thing};

/// Which part of the numbers of things the floor has, far from those of everything else.
const FLOOR: u64 = u64::MAX - 7;
/// Metres from the middle of the floor to its edge, between two lines on it, and half of how wide those are.
const WIDE: f32 = 15.0;
const LINES: f32 = 0.5;
const LINE: f32 = 0.004;
/// How high the camera looks, and how wide.
const MIDDLE: f32 = 0.92;
const LENS: f32 = 0.84;

#[derive(Clone, Debug, PartialEq)]
pub struct Studio {
    /// Her name in the cast.
    pub who: String,
    /// The background, linear, from 0 to 1.
    pub color: Vec3,
    /// Radians that the camera goes around her, to her left, and above her.
    pub around: f32,
    pub above: f32,
    /// Metres.
    pub away: f32,
}

impl Studio {
    pub fn of(who: &str) -> Self {
        Self { who: who.into(), color: Vec3::splat(0.05), around: 0.35, above: 0.08, away: 4.4 }
    }

    /// Looks at somebody who stands here and faces so many radians to her left of [`AHEAD`].
    fn camera(&self, feet: Vec3, faces: f32) -> Camera {
        let way = Quat::from_rotation_z(faces + self.around) * Quat::from_rotation_x(-self.above) * AHEAD;
        let at = feet + Vec3::Z * MIDDLE;
        Camera::looking(at + way * self.away, at, LENS)
    }
}

/// What a studio has on the card.
pub(crate) struct Room {
    shape: ShapeId,
    looks: [MaterialId; 2],
}

fn plain(color: Vec3) -> pack::Material {
    let values = [("color", color.to_array().to_vec()), ("rough", vec![0.85]), ("specular", vec![0.2])];
    pack::Material { kind: "plain".into(), values: values.map(|(name, it)| (name.into(), it)).into(), ..Default::default() }
}

/// The floor, and lines on it that show whether a foot stands and how far somebody goes.
fn floor() -> Result<Blobs> {
    let (mut points, mut indices) = (Vec::new(), Vec::new());
    let mut lay = |from: Vec2, to: Vec2, high: f32| {
        let first = points.len() as u32;
        points.extend([[from.x, from.y, high], [to.x, from.y, high], [to.x, to.y, high], [from.x, to.y, high]]);
        indices.extend([0, 1, 2, 0, 2, 3].map(|it| first + it));
    };
    lay(Vec2::splat(-WIDE), Vec2::splat(WIDE), 0.0);
    let count = (WIDE / LINES) as i32;
    for index in -count..=count {
        let at = index as f32 * LINES;
        lay(Vec2::new(at - LINE, -WIDE), Vec2::new(at + LINE, WIDE), 0.0006);
        lay(Vec2::new(-WIDE, at - LINE), Vec2::new(WIDE, at + LINE), 0.0006);
    }
    let part = |slot: &str, first: usize, count: usize| pack::MeshPart { slot: slot.into(), first: first as u32, count: count as u32, ..Default::default() };
    let parts = vec![part("floor", 0, 6), part("lines", 6, indices.len() - 6)];
    let frames = vec![pack::frame(Vec3::Z, Vec4::new(1.0, 0.0, 0.0, 1.0)); points.len()];
    let uv: Vec<[f32; 2]> = points.iter().map(|it| [it[0], it[1]]).collect();
    let mut out = Writer::default();
    out.put("points", "f32x3", &points).put("frames", "u32x2", &frames).put("uv", "f32x2", &uv).put("indices", "u32", &indices);
    let about = pack::Mesh { stamp: String::new(), parts, min: [-WIDE, -WIDE, 0.0], max: [WIDE, WIDE, 0.001], influences: 0, bones: Vec::new() };
    out.memory("mesh", &about)
}

impl Room {
    pub fn open(gpu: &mut Gpu, renderer: &mut Renderer) -> Result<Self> {
        let looks = [renderer.material(plain(Vec3::splat(0.05))), renderer.material(plain(Vec3::splat(0.2)))];
        Ok(Self { shape: renderer.shape(gpu, "a studio", &floor()?, looks.to_vec())?, looks })
    }

    pub fn paint(&self, renderer: &mut Renderer, color: Vec3) {
        // Lines are lighter than something dark and darker than something light.
        let light = color.dot(Vec3::new(0.21, 0.72, 0.07));
        let lines = if light < 0.3 { color + Vec3::splat(0.12) } else { color * 0.55 };
        for (look, color) in self.looks.into_iter().zip([color, lines]) {
            renderer.repaint(look, plain(color));
        }
    }

    /// Everything but herself. She stands at `feet` and faces so many radians to her left.
    pub fn fill(&self, studio: &Studio, feet: Vec3, faces: f32, frame: &mut Frame) {
        // The lines stay where they are while she walks over them.
        let middle = Vec3::new((feet.x / LINES).round() * LINES, (feet.y / LINES).round() * LINES, feet.z);
        frame.things.push(Thing {
            id: FLOOR,
            shape: self.shape,
            place: Affine3A::from_translation(middle),
            materials: self.looks.to_vec(),
            bend: None,
            seen: true,
            shadow: true,
            person: false,
        });
        frame.camera = studio.camera(feet, faces);
        let light = studio.color.max_element();
        // Something bright behind her lights her too, and then the lamps have less to do.
        frame.sky = studio.color.max(Vec3::splat(0.03));
        frame.lamps.extend(lamps(feet + Vec3::Z * 1.1, frame.camera.eye, 1.0 - 0.6 * light.clamp(0.0, 1.0)));
        frame.finish = Finish { curve: Curve::Agx, bloom: 0.0, ..Finish::default() };
        (frame.dome, frame.fog, frame.outside, frame.rain, frame.ripples, frame.next) = (None, None, None, None, None, None);
        (frame.powder, frame.wind) = (0.0, Vec3::ZERO);
        frame.smoke.clear();
        frame.dust.clear();
        frame.beams.clear();
        frame.flakes.clear();
        frame.soft.clear();
        frame.flesh.clear();
        frame.fades.clear();
        frame.leaving.clear();
    }
}

/// A large lamp beside the camera, a weak one at the other side and one from behind that parts her from the background.
fn lamps(at: Vec3, eye: Vec3, much: f32) -> Vec<Lamp> {
    let way = (eye - at).with_z(0.0).normalize_or(AHEAD);
    let right = Vec3::Z.cross(way);
    let panel = |from: Vec3, half: f32, light: f32, color: [f32; 3]| {
        let from = at + from * 3.0;
        let ahead = (at - from).normalize();
        let across = ahead.cross(Vec3::Z).normalize_or(Vec3::X);
        Lamp {
            kind: LampKind::Panel { across: across * half, up: across.cross(ahead) * half },
            at: from,
            ahead,
            power: Vec3::from(color) * light * much * from.distance_squared(at),
            radius: 0.05,
            reach: 40.0,
            shadow: true,
            people_only: false,
            mirrored: 0.0,
            housing: 0.0,
        }
    };
    vec![
        panel(way * 0.75 - right * 0.65 + Vec3::Z * 0.6, 0.9, 4.2, [1.0, 0.97, 0.93]),
        panel(way * 0.7 + right * 0.9 + Vec3::Z * 0.2, 0.9, 1.6, [0.92, 0.96, 1.0]),
        panel(-way * 0.8 + right * 0.5 + Vec3::Z * 0.8, 0.6, 3.4, [0.95, 0.97, 1.0]),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_camera_sees_all_of_her_from_every_side() {
        for (faces, around, above) in [(0.0, 0.0, 0.0), (1.9, -2.4, 0.4), (-0.7, 3.0, 0.1)] {
            let studio = Studio { around, above, ..Studio::of("A") };
            let feet = Vec3::new(3.0, -2.0, 0.4);
            let camera = studio.camera(feet, faces);
            for at in [feet, feet + Vec3::Z * 1.85] {
                let local = camera.turn.conjugate() * (at - camera.eye);
                // It looks along Y, and a picture is 16 to 9.
                let half = (LENS / 2.0).tan();
                assert!(local.y > 1.0 && (local.x / local.y).abs() < half * 0.5 && (local.z / local.y).abs() < half * 9.0 / 16.0, "{local} at {around}");
            }
            assert!((camera.eye.distance(feet + Vec3::Z * MIDDLE) - studio.away).abs() < 1e-3);
        }
        // In front of somebody who looks ahead.
        assert!(Studio { around: 0.0, above: 0.0, ..Studio::of("A") }.camera(Vec3::ZERO, 0.0).eye.normalize().dot(AHEAD) > 0.9);
    }

    #[test]
    fn a_floor_is_a_whole_mesh() {
        let floor = floor().unwrap();
        let about: pack::Mesh = floor.header().unwrap();
        let count = floor.get::<u32>("indices").unwrap().len();
        assert_eq!(about.parts.iter().map(|it| it.count as usize).sum::<usize>(), count);
        assert_eq!(floor.get::<[f32; 3]>("points").unwrap().len(), floor.get::<[u32; 2]>("frames").unwrap().len());
    }
}
