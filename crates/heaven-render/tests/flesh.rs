//! Skin that gives way to what it touches, read back from the card. On a machine without a graphics card set HEAVEN_NO_CARD=1.

use std::{
    path::Path,
    sync::{Mutex, MutexGuard, PoisonError},
};

use glam::{Affine3A, Quat, Vec2, Vec3};
use heaven_asset::{
    blob::{Blobs, Writer},
    pack,
    prop::Hull,
};
use heaven_gpu::Gpu;
use heaven_render::{Bend, Camera, Firm, Flesh, Frame, Lamp, LampKind, Quality, Renderer, Settle, ShapeId, Thing, cores};

const SIZE: [u32; 2] = [320, 200];
const RADIUS: f32 = 0.008;
const LONG: f32 = 0.06;
const AROUND: usize = 48;
const ALONG: usize = 80;
/// Nobody may be further beyond the near side than this.
const LEAST: f32 = 0.0003;

/// A finger along X with round ends, on two bones that meet in its middle. `far` is the radius of it.
fn finger(far: f32) -> Blobs {
    let (mut points, mut normals, mut shares, mut indices) = (vec![], vec![], vec![], vec![]);
    for a in 0..=ALONG {
        for b in 0..AROUND {
            let turn = b as f32 / AROUND as f32 * std::f32::consts::TAU;
            let ring = Vec3::new(0.0, turn.cos(), turn.sin());
            // Two halves of a ball with a tube between them.
            let way = (a as f32 / ALONG as f32 * (LONG + 2.0 * far) - far).clamp(-far, LONG + far);
            let (middle, lean) = if way < 0.0 {
                (0.0, way / far)
            } else if way > LONG {
                (LONG, (way - LONG) / far)
            } else {
                (way, 0.0)
            };
            let normal = (Vec3::X * lean + ring * (1.0 - lean * lean).max(0.0).sqrt()).normalize();
            points.push(Vec3::X * middle + normal * far);
            normals.push(normal);
            // Soft enough that the inside of a bend does not fold by itself.
            let second = (((way - LONG / 2.0) / 0.022 + 0.5).clamp(0.0, 1.0) * 65535.0) as u16;
            let rows = [(65535 - second, 0u16), (second, 1u16)];
            let [one, two] = if rows[0].0 >= rows[1].0 { rows } else { [rows[1], rows[0]] };
            shares.push(([one.1, two.1, 0, 0], [one.0, two.0, 0, 0]));
            if a < ALONG {
                let (at, next) = ((a * AROUND + b) as u32, (a * AROUND + (b + 1) % AROUND) as u32);
                let row = AROUND as u32;
                indices.extend([at, next, next + row, at, next + row, at + row]);
            }
        }
    }
    let frames: Vec<_> = normals.iter().map(|it| pack::frame(*it, it.any_orthonormal_vector().extend(1.0))).collect();
    let mut out = Writer::default();
    out.put("points", "f32x3", &points).put("frames", "u32x2", &frames).put("uv", "f32x2", &vec![Vec2::ZERO; points.len()]).put("indices", "u32", &indices);
    out.put("joints", "u16x4", &shares.iter().map(|it| it.0).collect::<Vec<_>>()).put("weights", "u16x4", &shares.iter().map(|it| it.1).collect::<Vec<_>>());
    let part = pack::MeshPart { slot: "skin".into(), first: 0, count: indices.len() as u32, casts_shadow: true, ..Default::default() };
    let (min, max) = (Vec3::new(-far, -far, -far), Vec3::new(LONG + far, far, far));
    let bones = vec!["near".into(), "end".into()];
    out.memory("mesh", &pack::Mesh { stamp: String::new(), parts: vec![part], min: min.into(), max: max.into(), influences: 4, bones }).unwrap()
}

/// Its two bones, bent by an angle in its middle.
fn bones(bent: f32) -> [Affine3A; 2] {
    let middle = Vec3::X * LONG / 2.0;
    [Affine3A::IDENTITY, Affine3A::from_translation(middle) * Affine3A::from_rotation_y(bent) * Affine3A::from_translation(-middle)]
}

static STUDIO: Mutex<Option<(Gpu, Renderer)>> = Mutex::new(None);

struct Room {
    guard: MutexGuard<'static, Option<(Gpu, Renderer)>>,
    skin: ShapeId,
    cores: Vec<Vec3>,
}

impl Room {
    fn new(settle: Settle) -> Option<Self> {
        if std::env::var_os("HEAVEN_NO_CARD").is_some() {
            return None;
        }
        let mut guard = STUDIO.lock().unwrap_or_else(PoisonError::into_inner);
        match guard.as_mut() {
            Some((gpu, renderer)) => renderer.reset(gpu, settle).unwrap(),
            None => {
                let mut gpu = Gpu::new(None).unwrap();
                let renderer = Renderer::new(&mut gpu, &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders"), SIZE, settle).unwrap();
                *guard = Some((gpu, renderer));
            }
        }
        let (gpu, renderer) = guard.as_mut().unwrap();
        let (skin, cores) = Self::add(gpu, renderer, RADIUS);
        Some(Self { guard, skin, cores })
    }

    fn parts(&mut self) -> (&mut Gpu, &mut Renderer) {
        let (gpu, renderer) = self.guard.as_mut().unwrap();
        (gpu, renderer)
    }

    fn add(gpu: &mut Gpu, renderer: &mut Renderer, far: f32) -> (ShapeId, Vec<Vec3>) {
        let blobs = finger(far);
        let paint = renderer.material(pack::Material { kind: "flesh".into(), ..Default::default() });
        let skin = renderer.shape(gpu, "finger", &blobs, vec![paint]).unwrap();
        let half = Vec3::X * LONG / 2.0;
        let cores = cores(&blobs, &[Some([Vec3::ZERO, half]), Some([half, Vec3::X * LONG])]).unwrap();
        renderer.flesh(gpu, skin, &cores).unwrap();
        (skin, cores)
    }

    fn frame(&self, bent: f32, firm: Vec<Firm>) -> Frame {
        let bend = Some(Bend { first: 0, cage: None, wrinkles: None });
        let skin = Thing { id: 7, shape: self.skin, place: Affine3A::IDENTITY, materials: vec![], bend, seen: true, shadow: true, person: true };
        Frame {
            camera: Camera::looking(Vec3::new(0.03, -0.25, 0.02), Vec3::new(0.03, 0.0, 0.0), 0.5),
            lamps: vec![Lamp {
                kind: LampKind::Sphere,
                at: Vec3::new(0.2, -0.4, 0.5),
                ahead: Vec3::NEG_Z,
                power: Vec3::splat(2.0),
                radius: 0.02,
                reach: 100.0,
                shadow: true,
                people_only: false,
                mirrored: 1.0,
                housing: 0.0,
            }],
            things: vec![skin],
            bones: bones(bent).to_vec(),
            flesh: vec![Flesh { on: 7, firm }],
            sky: Vec3::splat(0.3),
            cut: true,
            ..Default::default()
        }
    }

    fn draw(&mut self, frame: &Frame) -> Vec<Vec3> {
        let (gpu, renderer) = self.parts();
        renderer.draw(gpu, frame).unwrap();
        renderer.read_points(gpu, 7).unwrap()
    }

    /// Where the skin and its cores are with nothing around.
    fn bare(&mut self, bent: f32) -> (Vec<Vec3>, Vec<Vec3>) {
        let skin = self.draw(&self.frame(bent, vec![]));
        let blobs = finger(RADIUS);
        let (joints, weights) = (blobs.get::<[u16; 4]>("joints").unwrap(), blobs.get::<[u16; 4]>("weights").unwrap());
        let bones = bones(bent);
        let core = |(index, at): (usize, &Vec3)| {
            (0..2).map(|k| bones[usize::from(joints[index][k])].transform_point3(*at) * (f32::from(weights[index][k]) / 65535.0)).sum::<Vec3>()
        };
        (skin, self.cores.iter().enumerate().map(core).collect())
    }
}

impl Drop for Room {
    fn drop(&mut self) {
        if let Some((gpu, _)) = self.guard.as_ref() {
            let wrong = gpu.mistake();
            if !std::thread::panicking() {
                wrong.unwrap();
            }
        }
    }
}

fn at(hull: Hull, at: Vec3) -> Firm {
    Firm { hull, place: Affine3A::from_translation(at) }
}

/// Metres that a place is outside a hull. Worked out here by itself, and not as the shader does it.
fn off(hull: &Hull, at: Vec3) -> f32 {
    let two = |out: Vec2| out.max(Vec2::ZERO).length() + out.max_element().min(0.0);
    match hull {
        Hull::Box(half) => (at.abs() - *half).max(Vec3::ZERO).length() + (at.abs() - *half).max_element().min(0.0),
        Hull::Round(radius, half) => two(Vec2::new(at.truncate().length() - radius, at.z.abs() - half)),
        Hull::Pill(radius, half) => (at - Vec3::Z * at.z.clamp(-half, *half)).length() - radius,
        Hull::Ball(radius) => at.length() - radius,
        Hull::Tight(points) => {
            // Only used for boxes here.
            let half = points.iter().fold(Vec3::ZERO, |most, it| most.max(it.abs()));
            off(&Hull::Box(half), at)
        }
    }
}

/// How far the skin is beyond the side of a hull that one meets first on the way from its core, at most.
fn beyond(firm: &[Firm], cores: &[Vec3], skin: &[Vec3]) -> f32 {
    let mut most = 0.0f32;
    for it in firm {
        let back = it.place.inverse();
        for (core, at) in cores.iter().zip(skin) {
            assert!(at.is_finite());
            let (from, to) = (back.transform_point3(*core), back.transform_point3(*at));
            let steps = 1500;
            let Some(meets) = (0..=steps).map(|k| from.lerp(to, k as f32 / steps as f32)).find(|it2| off(&it.hull, *it2) <= 0.0) else { continue };
            let slope = |way: Vec3| off(&it.hull, meets + way * 1e-4) - off(&it.hull, meets - way * 1e-4);
            let side = Vec3::new(slope(Vec3::X), slope(Vec3::Y), slope(Vec3::Z)).normalize();
            most = most.max(side.dot(meets - to));
        }
    }
    most
}

/// All that a hand meets: a wall of a millimetre four millimetres in, a rod in the bend of a finger, a board that cuts across, and both again as
/// other kinds of hull.
fn cases() -> Vec<(&'static str, f32, Vec<Firm>)> {
    let wall = Vec3::new(0.05, 0.05, 0.0005);
    let corners = (0..8).map(|k| wall * Vec3::new([-1.0, 1.0][k & 1], [-1.0, 1.0][k >> 1 & 1], [-1.0, 1.0][k >> 2])).collect();
    let low = -(RADIUS - 0.004) - 0.0005;
    let across = Affine3A::from_rotation_x(std::f32::consts::FRAC_PI_2);
    vec![
        ("a thin wall", 0.0, vec![at(Hull::Box(wall), Vec3::new(0.03, 0.0, low))]),
        ("a thin wall out of points", 0.0, vec![at(Hull::Tight(corners), Vec3::new(0.03, 0.0, low))]),
        ("the rim of a thin wall", 0.0, vec![at(Hull::Box(wall), Vec3::new(-0.022, 0.0, low))]),
        (
            "a rod in a bent finger",
            1.3,
            vec![Firm { hull: Hull::Round(0.004, 0.05), place: Affine3A::from_translation(Vec3::new(0.024, 0.0, -0.0085)) * across }],
        ),
        ("a round stick", 0.6, vec![Firm { hull: Hull::Pill(0.005, 0.05), place: Affine3A::from_translation(Vec3::new(0.022, 0.0, -0.010)) * across }]),
        ("a ball", 0.3, vec![at(Hull::Ball(0.012), Vec3::new(0.02, 0.001, -0.0165))]),
        (
            "a turned board",
            0.2,
            vec![Firm {
                hull: Hull::Box(Vec3::new(0.01, 0.08, 0.02)),
                place: Affine3A::from_rotation_translation(Quat::from_rotation_y(0.4), Vec3::new(0.03, 0.0, -0.0268)),
            }],
        ),
        (
            "the corner of a box",
            0.0,
            vec![at(Hull::Box(wall), Vec3::new(0.02, 0.0, low)), at(Hull::Box(Vec3::new(0.0005, 0.05, 0.05)), Vec3::new(LONG + RADIUS - 0.003, 0.0, 0.0))],
        ),
    ]
}

#[test]
fn no_skin_is_beyond_the_near_side_of_anything() {
    let Some(mut room) = Room::new(Settle::Patience(1)) else { return };
    for (name, bent, firm) in cases() {
        let (still, cores) = room.bare(bent);
        let before = beyond(&firm, &cores, &still);
        let skin = room.draw(&room.frame(bent, firm.clone()));
        let after = beyond(&firm, &cores, &skin);
        assert!(before > 0.0015, "{name} hardly touches it");
        assert!(after < LEAST, "{name}: {:.2} mm", after * 1000.0);
        // Whatever is not near it stays where it was.
        let far = |at: &Vec3| firm.iter().all(|it| off(&it.hull, it.place.inverse().transform_point3(*at)) > 0.012);
        assert!(still.iter().zip(&skin).filter(|it| far(it.0)).all(|(a, b)| a == b), "{name} moves what it does not touch");
    }
}

#[test]
fn skin_goes_along_without_a_crease_and_no_triangle_turns_over() {
    let Some(mut room) = Room::new(Settle::Patience(1)) else { return };
    for (name, bent, firm) in cases() {
        let (still, _) = room.bare(bent);
        let skin = room.draw(&room.frame(bent, firm));
        let gone: Vec<Vec3> = skin.iter().zip(&still).map(|(a, b)| *a - *b).collect();
        let mut most = 0.0f32;
        for a in 1..ALONG - 1 {
            for b in 0..AROUND {
                let (one, next, up) = (a * AROUND + b, a * AROUND + (b + 1) % AROUND, (a + 1) * AROUND + b);
                for other in [next, up] {
                    most = most.max(gone[one].distance(gone[other]) / still[one].distance(still[other]).max(0.0003));
                }
            }
        }
        let blobs = finger(RADIUS);
        let look = |points: &[Vec3], it: &[u32]| {
            let [a, b, c] = [it[0], it[1], it[2]].map(|k| points[k as usize]);
            (b - a).cross(c - a)
        };
        let triangles = blobs.get::<u32>("indices").unwrap();
        // One that is squeezed to a tenth looks nowhere any more.
        let turned = triangles
            .chunks_exact(3)
            .filter(|it| look(&still, it).length() > 1e-9 && look(&skin, it).dot(look(&still, it).normalize()) < -0.1 * look(&still, it).length());
        let turned = turned.count();
        assert!(turned == 0, "{name} turns {turned} triangles over");
        assert!(most < 2.0, "{name}: one point goes {most} times as far as there is to the next");
    }
}

/// A thing that comes in small steps moves the skin in small steps, from nothing at the first touch.
#[test]
fn nothing_pops_when_something_comes_or_goes() {
    let Some(mut room) = Room::new(Settle::Patience(1)) else { return };
    let step = 0.0001;
    let wall = |in_by: f32, x: f32| vec![at(Hull::Box(Vec3::new(0.05, 0.05, 0.0005)), Vec3::new(x, 0.0, -RADIUS + in_by - 0.0005))];
    let rod = |in_by: f32| {
        let place = Affine3A::from_translation(Vec3::new(0.02, 0.0, -RADIUS + in_by - 0.004)) * Affine3A::from_rotation_x(std::f32::consts::FRAC_PI_2);
        vec![Firm { hull: Hull::Round(0.004, 0.05), place }]
    };
    let (still, _) = room.bare(0.0);
    let ways: [(&str, &dyn Fn(f32) -> Vec<Firm>); 3] =
        [("a wall", &|by| wall(by, 0.03)), ("its rim, from the side", &|by| wall(0.003, -0.030 + by * 4.0)), ("a rod", &rod)];
    for (name, way) in ways {
        let mut last: Option<Vec<Vec3>> = None;
        let mut most = 0.0f32;
        for k in -5..45 {
            let by = k as f32 * step;
            let skin = room.draw(&room.frame(0.0, way(by)));
            if k <= 0 && !name.starts_with("its") {
                let moved = skin.iter().zip(&still).map(|(a, b)| a.distance(*b)).fold(0.0, f32::max);
                assert!(moved < 1e-5, "{name} moves the skin by {:.3} mm before it touches it", moved * 1000.0);
            }
            if let Some(last) = &last {
                most = most.max(skin.iter().zip(last).map(|(a, b)| a.distance(*b)).fold(0.0, f32::max));
            }
            last = Some(skin);
        }
        assert!(most < 12.0 * step, "{name} moves a point by {:.2} mm at once", most * 1000.0);
    }
}

#[test]
fn a_picture_without_contact_stays_the_same_to_the_bit() {
    if std::env::var_os("HEAVEN_NO_CARD").is_some() {
        return;
    }
    let take = |edit: &dyn Fn(&mut Frame)| {
        let mut room = Room::new(Settle::Patience(4)).unwrap();
        let mut frame = room.frame(0.5, vec![]);
        edit(&mut frame);
        let skin = room.draw(&frame);
        let (gpu, renderer) = room.parts();
        (skin, renderer.read_light(gpu).unwrap())
    };
    let nobody = take(&|frame| frame.flesh.clear());
    assert!(take(&|_| ()) == nobody, "a list of nothing");
    let apart =
        |frame: &mut Frame| frame.flesh[0].firm = vec![at(Hull::Box(Vec3::splat(0.01)), Vec3::new(0.03, 0.0, -0.05)), at(Hull::Ball(0.01), Vec3::Y * 0.04)];
    assert!(take(&apart) == nobody, "something that does not touch her");
}

#[test]
fn motion_is_from_where_the_skin_was_drawn_to_where_it_is() {
    let Some(mut room) = Room::new(Settle::Network(Quality::Whole)) else { return };
    // Towards the eye, so that one sees the pressed side.
    let wall = |in_by: f32| vec![at(Hull::Box(Vec3::new(0.012, 0.0005, 0.05)), Vec3::new(0.03, -RADIUS + in_by - 0.0005, 0.0))];
    let mut frame = room.frame(0.0, wall(0.001));
    let mut last = room.draw(&frame);
    frame.cut = false;
    for (picture, in_by) in [0.001, 0.0022, 0.0022, 0.0022].into_iter().enumerate() {
        (frame.flesh[0].firm, frame.seconds) = (wall(in_by), (picture + 1) as f32 / 60.0);
        let skin = room.draw(&frame);
        let (motion, size) = {
            let (gpu, renderer) = room.parts();
            renderer.read_motion(gpu).unwrap()
        };
        let camera = frame.camera;
        let pixel = |at: Vec3| {
            let there = camera.turn.inverse() * (at - camera.eye);
            let side = Vec2::new(there.x, -there.z) / there.y / (camera.width / 2.0).tan();
            (side * 0.5 + Vec2::new(0.5, 0.5 * size[1] as f32 / size[0] as f32)) * size[0] as f32
        };
        let mut seen = 0;
        for (now, was) in skin.iter().zip(&last).filter(|it| it.0.y < -0.004 && (0.02..0.04).contains(&it.0.x)) {
            let at = pixel(*now);
            let found = Vec2::from(motion[at.y as usize * size[0] as usize + at.x as usize]);
            let wanted = pixel(*was) - at;
            assert!(found.distance(wanted) < 0.12, "picture {picture}: {found} instead of {wanted}");
            seen += 1;
        }
        assert!(seen > 50);
        let most = skin.iter().zip(&last).map(|(a, b)| a.distance(*b)).fold(0.0, f32::max);
        assert_eq!(most > 0.0008, picture == 1, "{most}");
        assert!(picture == 1 || most == 0.0);
        last = skin;
    }
}

/// Skin that is tucked in under a sleeve, with the same thing pressing on both.
#[test]
fn what_is_worn_stays_outside_the_skin_below_it() {
    let Some(mut room) = Room::new(Settle::Patience(1)) else { return };
    let skin_id = room.skin;
    let count = room.cores.len();
    let sleeve = {
        let (gpu, renderer) = room.parts();
        let (sleeve, _) = Room::add(gpu, renderer, RADIUS + 0.0008);
        // Three and a half millimetres in.
        renderer.tuck(gpu, skin_id, &vec![64; count]).unwrap();
        sleeve
    };
    for (name, bent, firm) in cases() {
        let mut frame = room.frame(bent, firm.clone());
        frame.things.push(Thing { id: 8, shape: sleeve, ..frame.things[0].clone() });
        frame.flesh.push(Flesh { on: 8, firm: firm.clone() });
        let skin = room.draw(&frame);
        let cloth = {
            let (gpu, renderer) = room.parts();
            renderer.read_points(gpu, 8).unwrap()
        };
        let through = |at: &Vec3| firm.iter().map(|it| -off(&it.hull, it.place.inverse().transform_point3(*at))).fold(f32::MIN, f32::max);
        assert!(cloth.iter().all(|it| through(it) < LEAST), "{name} goes through the sleeve");
        assert!(cloth.iter().chain(&skin).all(|it| it.is_finite()));
        // Wherever the sleeve lies on something, the skin is behind it.
        let pressed = |it: &(&Vec3, &Vec3)| through(it.0) > -0.0003;
        let gaps: Vec<f32> = cloth.iter().zip(&skin).filter(pressed).map(|(cloth, skin)| through(cloth) - through(skin)).collect();
        assert!(gaps.len() > 20 && gaps.iter().all(|it| *it > 0.0005), "{name} shows skin through the sleeve");
        let edges = |points: &[Vec3]| {
            let edge = |k: usize| points[k].distance(points[k + AROUND]);
            (AROUND..count - 2 * AROUND).map(edge).fold(0.0, f32::max)
        };
        assert!(edges(&cloth) < 0.004, "{name} tears the sleeve: {}", edges(&cloth));
    }
}

/// How deep skin lies under clothes, against how deep its bone lies. A shin or a wrist has its bone right below the skin, so a tuck takes the
/// skin past it.
#[test]
fn skin_that_is_tucked_past_its_bone_never_comes_out() {
    let Some(mut room) = Room::new(Settle::Patience(1)) else { return };
    let line = Some([Vec3::Z * -0.030, Vec3::new(LONG / 2.0, 0.0, -0.030)]);
    let next = Some([Vec3::new(LONG / 2.0, 0.0, -0.030), Vec3::new(LONG, 0.0, -0.030)]);
    let [arm, sleeve] = {
        let (gpu, renderer) = room.parts();
        let paint = renderer.material(pack::Material { kind: "flesh".into(), ..Default::default() });
        [0.040, 0.042].map(|far| {
            let blobs = finger(far);
            let shape = renderer.shape(gpu, "arm", &blobs, vec![paint]).unwrap();
            renderer.flesh(gpu, shape, &cores(&blobs, &[line, next]).unwrap()).unwrap();
            shape
        })
    };
    let rest: Vec<Vec3> = finger(0.040).get::<[f32; 3]>("points").unwrap().iter().map(|it| Vec3::from(*it)).collect();
    let below: Vec<usize> = (0..rest.len()).filter(|it| (0.01..0.05).contains(&rest[*it].x) && rest[*it].z < -0.038).collect();
    assert!(below.len() > 10);
    // A thick board presses 15 millimetres into the sleeve, and a thin wall stands between the bone and skin that is tucked far in.
    let board = at(Hull::Box(Vec3::new(0.1, 0.1, 0.010)), Vec3::new(0.03, 0.0, -0.037));
    let wall = at(Hull::Box(Vec3::new(0.1, 0.1, 0.0005)), Vec3::new(0.03, 0.0, -0.028));
    // And one on the far side of the arm, which that skin has nothing to do with.
    let over = at(Hull::Box(Vec3::new(0.1, 0.1, 0.0005)), Vec3::new(0.03, 0.0, 0.037));
    for tuck in [64u8, 128, 182, 220, 255] {
        {
            let (gpu, renderer) = room.parts();
            renderer.tuck(gpu, arm, &vec![tuck; rest.len()]).unwrap();
        }
        let mut draw = |firm: Vec<Firm>| {
            let mut frame = room.frame(0.0, firm.clone());
            frame.things[0].shape = arm;
            frame.things.push(Thing { id: 8, shape: sleeve, ..frame.things[0].clone() });
            frame.flesh.push(Flesh { on: 8, firm });
            let skin = room.draw(&frame);
            let cloth = {
                let (gpu, renderer) = room.parts();
                renderer.read_points(gpu, 8).unwrap()
            };
            (skin, cloth)
        };
        let (bare, _) = draw(vec![]);
        let (skin, cloth) = draw(vec![board.clone()]);
        let through = below.iter().filter(|it| skin[**it].z < cloth[**it].z).count();
        let low = |points: &[Vec3]| below.iter().map(|it| points[*it].z).fold(f32::MAX, f32::min) * 1000.0;
        assert_eq!(through, 0, "tucked by {tuck}");
        assert!(low(&cloth) > -27.0 - LEAST * 1000.0 && low(&skin) > low(&cloth) + 0.5);
        let (skin, _) = draw(vec![wall.clone()]);
        let pulled = below.iter().map(|it| bare[*it].z - skin[*it].z).fold(f32::MIN, f32::max) * 1000.0;
        assert!(pulled < 0.001, "a wall behind the bone pulls skin that is tucked by {tuck} out by {pulled:.2} mm");
        let (skin, _) = draw(vec![over.clone()]);
        assert!(below.iter().all(|it| skin[*it] == bare[*it]), "a wall on the other side moves skin that is tucked by {tuck}");
    }
}

/// One row of what keeps cloth off the skin, as `heaven_bake` writes them.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Keep {
    anchor: u32,
    skin: [u16; 8],
    least: u16,
    limit: u16,
}

/// Cloth of the wardrobe library: a sleeve, and behind its points the skin below it, which it stays off by so many metres.
fn kept(skin: f32, gap: f32) -> Blobs {
    let (around, along, long) = (48usize, 60usize, 0.12f32);
    let places = |far: f32| {
        (0..=along).flat_map(move |a| {
            (0..around).map(move |b| {
                let turn = b as f32 / around as f32 * std::f32::consts::TAU;
                let normal = Vec3::new(0.0, turn.cos(), turn.sin());
                (Vec3::X * (a as f32 / along as f32 * long) + normal * far, normal)
            })
        })
    };
    let all: Vec<(Vec3, Vec3)> = places(skin + gap).chain(places(skin)).collect();
    let count = all.len() / 2;
    let indices: Vec<u32> = (0..along)
        .flat_map(|a| (0..around).map(move |b| ((a * around + b) as u32, (a * around + (b + 1) % around) as u32)))
        .flat_map(|(at, next)| [at, next, next + around as u32, at, next + around as u32, at + around as u32])
        .collect();
    // LOWEST in shaders/keep.slang is a tenth of a metre.
    let least = ((gap + 0.1) * 1e5).round() as u16;
    let keeps: Vec<Keep> = (0..count).map(|it| Keep { anchor: it as u32, skin: [it as u16; 8], least, limit: 0 }).collect();
    let mut out = Writer::default();
    out.put("points", "f32x3", &all.iter().map(|it| it.0).collect::<Vec<_>>());
    out.put("frames", "u32x2", &all.iter().map(|it| pack::frame(it.1, it.1.any_orthonormal_vector().extend(1.0))).collect::<Vec<_>>());
    out.put("uv", "f32x2", &vec![Vec2::ZERO; all.len()]).put("indices", "u32", &indices);
    out.put("joints", "u16x4", &vec![[0u16; 4]; all.len()]).put("weights", "u16x4", &vec![[65535u16, 0, 0, 0]; all.len()]);
    out.put("keeps", "u32x6", bytemuck::cast_slice::<Keep, [u32; 6]>(&keeps));
    let part = pack::MeshPart { slot: "cloth".into(), first: 0, count: indices.len() as u32, casts_shadow: true, ..Default::default() };
    let far = skin + gap;
    let (min, max) = (Vec3::new(0.0, -far, -far), Vec3::new(long, far, far));
    out.memory("mesh", &pack::Mesh { stamp: String::new(), parts: vec![part], min: min.into(), max: max.into(), influences: 4, bones: vec!["arm".into()] })
        .unwrap()
}

/// What keeps cloth off the skin may not push it through what presses on both.
#[test]
fn cloth_that_is_kept_off_the_skin_stays_before_a_wall() {
    let Some(mut room) = Room::new(Settle::Patience(1)) else { return };
    let blobs = kept(0.030, 0.005);
    let shape = {
        let (gpu, renderer) = room.parts();
        let paint = renderer.material(pack::Material { kind: "flesh".into(), ..Default::default() });
        renderer.shape(gpu, "kept", &blobs, vec![paint]).unwrap()
    };
    let inside = cores(&blobs, &[Some([Vec3::ZERO, Vec3::X * 0.12])]).unwrap();
    for with_cores in [false, true] {
        if with_cores {
            let (gpu, renderer) = room.parts();
            renderer.flesh(gpu, shape, &inside).unwrap();
        }
        let count = inside.len() / 2;
        let wall = at(Hull::Box(Vec3::new(0.03, 0.1, 0.0005)), Vec3::new(0.06, 0.0, -0.0285));
        let mut frame = room.frame(0.0, vec![]);
        frame.things[0].shape = shape;
        let bare = room.draw(&frame);
        frame.flesh[0].firm = vec![wall.clone()];
        let cloth = room.draw(&frame);
        let low = |points: &[Vec3]| points[..count].iter().map(|it| it.z).fold(f32::MAX, f32::min) * 1000.0;
        let most = beyond(std::slice::from_ref(&wall), &inside[..count], &cloth[..count]) * 1000.0;
        assert!((low(&bare) + 35.0).abs() < 0.05, "it is kept off its skin: {:.2}", low(&bare));
        assert!(most < LEAST * 1000.0, "{most:.2} mm beyond the wall");
        // What is far from the wall is still kept off the skin.
        assert!(bare[..count].iter().zip(&cloth[..count]).filter(|it| it.0.z > 0.0).all(|(a, b)| a == b));
    }
}

/// A metre has to stay a metre, or the skin would be measured with the wrong one.
#[test]
fn something_firm_that_is_stretched_or_flat_is_refused() {
    let Some(mut room) = Room::new(Settle::Patience(1)) else { return };
    let hull = || Hull::Box(Vec3::new(0.005, 0.005, 0.00005));
    let here = Affine3A::from_translation(Vec3::new(0.03, 0.0, -0.0045));
    let places = [
        Affine3A::ZERO,
        here * Affine3A::from_scale(Vec3::splat(10.0)),
        here * Affine3A::from_scale(Vec3::new(1.0, 1.0, 0.0)),
        here * Affine3A::from_scale(Vec3::new(1.0, 1.02, 1.0)),
    ];
    for place in places {
        let frame = room.frame(0.0, vec![Firm { hull: hull(), place }]);
        let (gpu, renderer) = room.parts();
        let why = renderer.draw(gpu, &frame).map(|_| ()).expect_err("it stretches").to_string();
        assert!(why.contains("stretch"), "{why}");
    }
    // Turned and moved is fine, and so is a picture after all of that.
    let place = here * Affine3A::from_rotation_z(0.7) * Affine3A::from_rotation_x(1.1);
    assert!(room.draw(&room.frame(0.0, vec![Firm { hull: hull(), place }])).iter().all(|it| it.is_finite()));
}

/// `cargo test -p heaven-render --test flesh what_it_costs -- --ignored --nocapture`, on a card that has nothing else to do.
#[test]
#[ignore = "measures time"]
fn what_it_costs() {
    let Some(mut room) = Room::new(Settle::Patience(1)) else { return };
    // Two people with two hands of five fingers, each finger as fine as in a close-up, and ten hulls around every hand.
    let mut frame = room.frame(0.8, vec![]);
    let one = frame.things.remove(0);
    let count = 4 * 5 * 2;
    frame.bones.clear();
    frame.flesh.clear();
    for k in 0..count {
        let place = Affine3A::from_translation(Vec3::new(0.1 * (k / 10) as f32, 0.02 * (k % 5) as f32 + 0.1 * (k / 5 % 2) as f32, 0.0));
        frame.things.push(Thing { id: 7 + k as u64, bend: Some(Bend { first: frame.bones.len() as u32, cage: None, wrinkles: None }), ..one.clone() });
        frame.bones.extend(bones(0.8).map(|it| place * it));
    }
    // An open box in the bend of the fingers, and five more things that lie about.
    let hulls = |k: usize| -> Vec<Firm> {
        let hand = Vec3::new(0.1 * (k / 10) as f32 + 0.012, 0.04 + 0.1 * (k / 5 % 2) as f32, -0.017);
        let (wide, deep, high) = (0.0115, 0.045, 0.028);
        let walls = [
            (Vec3::new(wide, deep, 0.0005), Vec3::Z * 0.011),
            (Vec3::new(wide, deep, 0.0005), Vec3::Z * -0.011),
            (Vec3::new(0.0005, deep, 0.0115), Vec3::X * wide),
            (Vec3::new(0.0005, deep, 0.0115), Vec3::X * -wide),
            (Vec3::new(wide, 0.0005, 0.0115), Vec3::Y * deep),
        ];
        let about = (0..5).map(|n| at(Hull::Round(0.004, high), hand + Vec3::new(0.02 * n as f32 - 0.04, 0.01 * n as f32, -0.05)));
        walls.into_iter().map(|(half, off)| at(Hull::Box(half), hand + off)).chain(about).collect()
    };
    let mut bend = |flesh: bool| {
        frame.flesh = if flesh { (0..count).map(|k| Flesh { on: 7 + k as u64, firm: hulls(k) }).collect() } else { vec![] };
        let mut all = Vec::new();
        for k in 0..80 {
            frame.cut = k == 0;
            let (_, timings) = {
                let (gpu, renderer) = room.parts();
                renderer.draw(gpu, &frame).unwrap()
            };
            if k > 20 {
                all.push(timings.iter().filter(|it| it.name == "bend").map(|it| it.ms).sum::<f32>());
            }
        }
        all.sort_by(f32::total_cmp);
        all[all.len() / 2]
    };
    let (without, with) = (bend(false), bend(true));
    assert!(with - without < 0.1);
}
