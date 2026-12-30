//! Pictures of simple rooms, held against what pencil and paper say. On a machine without a graphics card set HEAVEN_NO_CARD=1.

use std::{
    collections::BTreeMap,
    path::Path,
    sync::{Mutex, MutexGuard, PoisonError},
};

use glam::{Affine3A, Vec2, Vec3, Vec4};
use heaven_asset::{
    blob::{Blobs, Writer},
    pack,
};
use heaven_gpu::Gpu;
use heaven_render::{Bend, Billow, Camera, DlssPreset, Finish, Flakes, Frame, Lamp, LampKind, Next, Outside, Quality, Renderer, Settle, Smoke, Thing};

/// Boxes, each one with a middle and half of its size.
fn boxes(name: &str, all: &[(Vec3, Vec3)]) -> Blobs {
    boxes_on(name, all, false)
}

/// The same, and with `bone` all of it hangs on one bone, as clothes do.
fn boxes_on(name: &str, all: &[(Vec3, Vec3)], bone: bool) -> Blobs {
    let (mut points, mut frames, mut uv, mut indices) = (vec![], vec![], vec![], vec![]);
    for (middle, half) in all {
        for axis in 0..3 {
            for side in [-1.0f32, 1.0] {
                let mut normal = Vec3::ZERO;
                normal[axis] = side;
                let (one, two) = normal.any_orthonormal_pair();
                let first = points.len() as u32;
                for (a, b) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                    points.push(*middle + (normal + one * a + two * b) * *half);
                    frames.push(pack::frame(normal, Vec4::from((one, 1.0))));
                    uv.push([a, b]);
                }
                let turn = if one.cross(two).dot(normal) > 0.0 { [0, 1, 2, 0, 2, 3] } else { [0, 2, 1, 0, 3, 2] };
                indices.extend(turn.map(|corner| first + corner));
            }
        }
    }
    let (min, max) = points.iter().fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(low, high), at| (low.min(*at), high.max(*at)));
    let mut out = Writer::default();
    out.put("points", "f32x3", &points).put("frames", "u32x2", &frames).put("uv", "f32x2", &uv).put("indices", "u32", &indices);
    if bone {
        out.put("joints", "u16x4", &vec![[0u16; 4]; points.len()]).put("weights", "u16x4", &vec![[65535u16, 0, 0, 0]; points.len()]);
    }
    let path = std::env::temp_dir().join(format!("heaven-light-{}-{name}", std::process::id()));
    let part = pack::MeshPart { slot: "all".into(), first: 0, count: indices.len() as u32, casts_shadow: true, ..Default::default() };
    out.save(
        &path,
        "mesh",
        &pack::Mesh {
            stamp: String::new(),
            parts: vec![part],
            min: min.into(),
            max: max.into(),
            influences: if bone { 4 } else { 0 },
            bones: if bone { vec!["root".into()] } else { vec![] },
        },
    )
    .unwrap();
    let blobs = Blobs::open(&path).unwrap();
    std::fs::remove_file(path).unwrap();
    blobs
}

fn matte(color: f32) -> pack::Material {
    pack::Material {
        kind: "plain".into(),
        values: BTreeMap::from([("color".into(), vec![color; 3]), ("rough".into(), vec![1.0]), ("specular".into(), vec![0.0])]),
        ..Default::default()
    }
}

/// DLSS keeps one state for the whole program, so only one room is open at a time.
/// Tests share one warm Gpu + Renderer and reset scene/temporal state between runs.
static STUDIO: Mutex<Option<(Gpu, Renderer)>> = Mutex::new(None);

struct Room {
    guard: MutexGuard<'static, Option<(Gpu, Renderer)>>,
    fresh: bool,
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
                let shaders = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders");
                let renderer = Renderer::new(&mut gpu, &shaders, [256, 144], settle).unwrap();
                *guard = Some((gpu, renderer));
            }
        }
        Some(Self { guard, fresh: false })
    }

    fn fresh(settle: Settle) -> Option<Self> {
        if std::env::var_os("HEAVEN_NO_CARD").is_some() {
            return None;
        }
        let mut guard = STUDIO.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((gpu, renderer)) = guard.take() {
            renderer.close(&gpu);
        }
        let mut gpu = Gpu::new(None).unwrap();
        let shaders = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders");
        let renderer = Renderer::new(&mut gpu, &shaders, [256, 144], settle).unwrap();
        *guard = Some((gpu, renderer));
        Some(Self { guard, fresh: true })
    }

    fn parts(&mut self) -> (&mut Gpu, &mut Renderer) {
        let (gpu, renderer) = self.guard.as_mut().unwrap();
        (gpu, renderer)
    }

    fn renderer(&self) -> &Renderer {
        &self.guard.as_ref().unwrap().1
    }

    fn renderer_mut(&mut self) -> &mut Renderer {
        &mut self.guard.as_mut().unwrap().1
    }

    fn stand(&mut self, name: &str, all: &[(Vec3, Vec3)], material: pack::Material, id: u64) -> Thing {
        let (gpu, renderer) = self.parts();
        let paint = renderer.material(material);
        let shape = renderer.shape(gpu, name, &boxes(name, all), vec![paint]).unwrap();
        Thing { id, shape, place: Affine3A::IDENTITY, materials: vec![], bend: None, seen: true, shadow: true, person: false }
    }

    /// The light in the middle of the picture, averaged over a few pixels.
    fn middle(&mut self, frame: &Frame, times: u32) -> Vec3 {
        let (gpu, renderer) = self.parts();
        for _ in 0..times {
            renderer.draw(gpu, frame).unwrap();
        }
        let light = renderer.read_light(gpu).unwrap();
        let mut sum = Vec3::ZERO;
        for y in 68..76 {
            for x in 124..132 {
                sum += Vec4::from(light[y * 256 + x]).truncate();
            }
        }
        sum / 64.0
    }
}

impl Drop for Room {
    fn drop(&mut self) {
        if self.fresh {
            if let Some((gpu, renderer)) = self.guard.take() {
                renderer.close(&gpu);
            }
        } else if let Some((gpu, _)) = self.guard.as_ref() {
            let wrong = gpu.mistake();
            if !std::thread::panicking() {
                wrong.unwrap();
            }
        }
    }
}

fn lamp(at: Vec3, power: f32) -> Lamp {
    Lamp {
        kind: LampKind::Sphere,
        at,
        ahead: Vec3::NEG_Z,
        power: Vec3::splat(power),
        radius: 0.05,
        reach: 1000.0,
        shadow: true,
        people_only: false,
        mirrored: 1.0,
        housing: 0.0,
    }
}

fn near(found: Vec3, wanted: f32, share: f32) {
    assert!((found - wanted).abs().max_element() < wanted * share, "{found} is not {wanted}");
}

/// One floor and one lamp: the light is the power over the distance squared, times the colour over pi.
#[test]
fn a_lamp_over_a_floor() {
    for settle in [
        Settle::Patience(64),
        Settle::Network(Quality::Whole),
        Settle::Network(Quality::Performance),
        Settle::Own(Quality::Whole),
        Settle::Own(Quality::Performance),
    ] {
        let Some(mut room) = Room::new(settle) else { return };
        let floor = room.stand("floor", &[(Vec3::new(0.0, 0.0, -0.5), Vec3::new(20.0, 20.0, 0.5))], matte(0.5), 1);
        let frame = Frame {
            camera: Camera::looking(Vec3::new(0.0, -3.0, 3.0), Vec3::ZERO, 0.4),
            lamps: vec![lamp(Vec3::new(0.0, 0.0, 2.0), 100.0)],
            things: vec![floor],
            finish: Finish::default(),
            ..Default::default()
        };
        let times = if matches!(settle, Settle::Patience(_)) { 1 } else { 48 };
        near(room.middle(&frame, times), 0.5 / std::f32::consts::PI * 25.0, 0.04);
    }
}

/// How far away something is, straight ahead as the lens counts it, and that nothing stands in the sky.
#[test]
fn the_distance_to_a_point_in_the_picture() {
    for settle in [Settle::Network(Quality::Balanced), Settle::Own(Quality::Whole)] {
        let Some(mut room) = Room::new(settle) else { return };
        // A box to the left with its front at 4 m, and a wall behind the lower half at 9 m.
        let boxes = [(Vec3::new(-1.5, 4.5, 0.0), Vec3::splat(0.5)), (Vec3::new(0.0, 9.5, -10.0), Vec3::new(20.0, 0.5, 10.0))];
        let things = vec![room.stand("depths", &boxes, matte(0.5), 1)];
        let frame = Frame {
            camera: Camera::looking(Vec3::ZERO, Vec3::Y, 1.2),
            lamps: vec![lamp(Vec3::new(0.0, 0.0, 3.0), 100.0)],
            things,
            finish: Finish::default(),
            ..Default::default()
        };
        let (gpu, renderer) = room.parts();
        for _ in 0..4 {
            renderer.draw(gpu, &frame).unwrap();
        }
        // The middle of the box lies 1.5 m to the side at 4 m, and half of the picture is tan(0.6) wide there.
        let left = 0.5 - 1.5 / 4.0 / 0.6_f32.tan() / 2.0;
        let mut at = |x: f32, y: f32| renderer.read_distance(gpu, [x, y]).unwrap();
        assert!((at(left, 0.5).unwrap() - 4.0).abs() < 0.02);
        assert!((at(0.75, 0.8).unwrap() - 9.0).abs() < 0.05);
        assert_eq!(at(0.75, 0.1), None);
        // Neither the edges nor anything past them are a mistake.
        assert!(at(1.0, 1.0).is_some() && at(2.0, 2.0).is_some());
    }
}

/// A lit panel close to the floor, against the sum over its surface.
#[test]
fn a_panel_over_a_floor() {
    let Some(mut room) = Room::new(Settle::Patience(256)) else { return };
    let floor = room.stand("floor", &[(Vec3::new(0.0, 0.0, -0.5), Vec3::new(20.0, 20.0, 0.5))], matte(0.5), 1);
    let (half, high, power) = (0.6, 1.0, 20.0);
    let panel = Lamp { kind: LampKind::Panel { across: Vec3::X * half, up: Vec3::Y * half }, ..lamp(Vec3::Z * high, power) };
    let frame = Frame { camera: Camera::looking(Vec3::new(0.0, -3.0, 3.0), Vec3::ZERO, 0.4), lamps: vec![panel], things: vec![floor], ..Default::default() };
    let mut sum = 0.0;
    for x in 0..100 {
        for y in 0..100 {
            let (x, y) = ((x as f32 / 50.0 - 0.99) * half, (y as f32 / 50.0 - 0.99) * half);
            sum += power * high * high / (x * x + y * y + high * high).powi(2) / 1e4;
        }
    }
    near(room.middle(&frame, 1), 0.5 / std::f32::consts::PI * sum, 0.03);
}

/// A small panel high above, which fades towards its reach. Alone, and with others that have to be asked in turn.
#[test]
fn a_small_panel_far_above() {
    let Some(mut room) = Room::new(Settle::Patience(400)) else { return };
    let floor = room.stand("floor", &[(Vec3::new(0.0, 0.0, -0.5), Vec3::new(20.0, 20.0, 0.5))], matte(0.4), 1);
    let small = |at: Vec3, power: f32, half: f32, reach: f32| Lamp {
        kind: LampKind::Panel { across: Vec3::X * half, up: Vec3::NEG_Y * half },
        radius: 0.005,
        reach,
        ..lamp(at, power)
    };
    let far = small(Vec3::Z * 14.0, 226.0, 0.1, 20.0);
    let light = 226.0 / 196.0 * (1.0 - (196.0f32 / 400.0).powi(2)).powi(2);
    let mut frame = Frame { camera: Camera::looking(Vec3::new(0.0, -3.0, 3.0), Vec3::ZERO, 0.4), lamps: vec![far], things: vec![floor], ..Default::default() };
    near(room.middle(&frame, 1), 0.4 / std::f32::consts::PI * light, 0.03);
    let near_one = lamp(Vec3::new(0.5, 0.0, 2.0), 3.0);
    let more = 3.0 * 2.0 / 4.25f32.powf(1.5);
    frame.lamps = vec![near_one, far, lamp(Vec3::new(0.0, 0.0, -5.0), 50.0)];
    near(room.middle(&frame, 1), 0.4 / std::f32::consts::PI * (light + more), 0.03);
}

/// A plate between the lamp and the floor leaves nothing.
#[test]
fn a_plate_throws_a_shadow() {
    let Some(mut room) = Room::new(Settle::Patience(16)) else { return };
    let floor = room.stand("floor", &[(Vec3::new(0.0, 0.0, -0.5), Vec3::new(20.0, 20.0, 0.5))], matte(0.5), 1);
    let plate = room.stand("plate", &[(Vec3::new(0.0, 0.0, 1.0), Vec3::new(0.5, 0.5, 0.01))], matte(0.0), 2);
    let frame = Frame {
        camera: Camera::looking(Vec3::new(0.0, -3.0, 0.8), Vec3::ZERO, 0.4),
        lamps: vec![lamp(Vec3::new(0.0, 0.0, 2.0), 100.0)],
        things: vec![floor, plate],
        ..Default::default()
    };
    let light = room.middle(&frame, 1);
    assert!(light.max_element() < 0.02, "{light}");
}

/// A piece of the wardrobe library has no material of its own, only the one that somebody wears it in. Rays ask for that one, also
/// when she changes it.
#[test]
fn clothes_throw_the_shadow_of_what_somebody_wears() {
    let Some(mut room) = Room::new(Settle::Patience(16)) else { return };
    let floor = room.stand("floor", &[(Vec3::new(0.0, 0.0, -0.5), Vec3::new(20.0, 20.0, 0.5))], matte(0.5), 1);
    let (gpu, renderer) = room.parts();
    let [cloth, hidden] = [matte(0.0), pack::Material { kind: "hidden".into(), ..Default::default() }].map(|it| renderer.material(it));
    let shape = renderer.shape(gpu, "worn", &boxes_on("worn", &[(Vec3::new(0.0, 0.0, 1.0), Vec3::new(0.5, 0.5, 0.01))], true), vec![hidden]).unwrap();
    let bend = Some(Bend { first: 0, cage: None, wrinkles: None });
    let mut worn = Thing { id: 2, shape, place: Affine3A::IDENTITY, materials: vec![cloth], bend, seen: true, shadow: true, person: true };
    let frame = |worn: &Thing| Frame {
        camera: Camera::looking(Vec3::new(0.0, -3.0, 0.8), Vec3::ZERO, 0.4),
        lamps: vec![lamp(Vec3::new(0.0, 0.0, 2.0), 100.0)],
        things: vec![floor.clone(), worn.clone()],
        bones: vec![Affine3A::IDENTITY],
        ..Default::default()
    };
    let dark = room.middle(&frame(&worn), 1);
    assert!(dark.max_element() < 0.02, "{dark} reaches the floor under it");
    worn.materials = vec![hidden];
    near(room.middle(&frame(&worn), 1), 0.5 / std::f32::consts::PI * 25.0, 0.06);
    worn.materials = vec![cloth];
    let dark = room.middle(&frame(&worn), 1);
    assert!(dark.max_element() < 0.02, "{dark} reaches the floor after she put it on again");
}

/// Whoever one looks through wears a collar around the eyes. Nobody sees that part, and it still keeps the light away.
#[test]
fn what_stands_around_the_eyes_is_not_drawn_and_still_throws_its_shadow() {
    let Some(mut room) = Room::new(Settle::Patience(16)) else { return };
    // The coat is out of the picture, and the collar right before the eye.
    let whole = boxes_on("collar", &[(Vec3::new(0.0, 5.0, 1.0), Vec3::new(0.1, 0.1, 0.01)), (Vec3::new(0.0, 0.0, 1.0), Vec3::new(0.5, 0.5, 0.01))], true);
    let mut about: pack::Mesh = whole.header().unwrap();
    about.parts[0].around = 36;
    let mut out = Writer::default();
    for (name, it) in whole.names() {
        out.copy(name, &it.kind, whole.bytes(name).unwrap());
    }
    let coat = out.memory("mesh", &about).unwrap();
    let floor = room.stand("floor", &[(Vec3::new(0.0, 0.0, -0.5), Vec3::new(20.0, 20.0, 0.5))], matte(0.5), 1);
    let (gpu, renderer) = room.parts();
    let cloth = renderer.material(matte(0.0));
    let shape = renderer.shape(gpu, "coat", &coat, vec![cloth]).unwrap();
    let worn = Thing {
        id: 2,
        shape,
        place: Affine3A::IDENTITY,
        materials: vec![],
        bend: Some(Bend { first: 0, cage: None, wrinkles: None }),
        seen: true,
        shadow: true,
        person: true,
    };
    let mut frame = Frame {
        camera: Camera::looking(Vec3::Z * 1.6, Vec3::new(0.0, 0.3, 0.0), 0.05),
        lamps: vec![lamp(Vec3::new(0.0, 0.3, 3.0), 100.0), lamp(Vec3::new(0.0, -3.0, 0.5), 20.0)],
        things: vec![floor, worn],
        bones: vec![Affine3A::IDENTITY],
        ..Default::default()
    };
    let collar = room.middle(&frame, 1);
    assert!(collar.max_element() < 0.02, "{collar} is not her black collar");
    frame.viewers.push(2..3);
    let shade = room.middle(&frame, 1);
    frame.things.pop();
    let open = room.middle(&frame, 1);
    println!("the floor through her collar: {shade} with it, {open} without");
    assert!(shade.max_element() > 0.02, "{shade}: her collar still stands before her eyes");
    assert!(shade.max_element() < 0.5 * open.max_element(), "{shade} of {open}: her collar throws no shadow");
}

/// What rays meet of clothes may lie a little in front of what is drawn once she moves. That is no shadow on itself, and what is
/// further away still is in the shade.
#[test]
fn a_coarse_shape_in_front_of_the_cloth_does_not_darken_it() {
    let Some(mut room) = Room::new(Settle::Patience(16)) else { return };
    // Two plates, a centimetre above each other. Only the lower one is drawn, and rays only meet the upper one.
    let whole = boxes_on("coarse", &[(Vec3::new(0.0, 0.0, 1.0), Vec3::new(0.5, 0.5, 0.005)), (Vec3::new(0.0, 0.0, 1.015), Vec3::new(0.5, 0.5, 0.005))], true);
    let mut about: pack::Mesh = whole.header().unwrap();
    let indices = whole.get::<u32>("indices").unwrap();
    let mut out = Writer::default();
    for (name, it) in whole.names().filter(|(name, _)| *name != "indices") {
        out.copy(name, &it.kind, whole.bytes(name).unwrap());
    }
    out.put("indices", "u32", &indices[..36]).put("rays", "u32", &indices[36..]);
    (about.parts[0].count, about.parts[0].rays) = (36, [0, 36]);
    let path = std::env::temp_dir().join(format!("heaven-light-{}-rays", std::process::id()));
    out.save(&path, "mesh", &about).unwrap();
    let cloth = Blobs::open(&path).unwrap();
    std::fs::remove_file(path).unwrap();
    let floor = room.stand("floor", &[(Vec3::new(0.0, 0.0, -0.5), Vec3::new(20.0, 20.0, 0.5))], matte(0.5), 1);
    let (gpu, renderer) = room.parts();
    let paint = renderer.material(matte(0.5));
    let shape = renderer.shape(gpu, "coarse", &cloth, vec![paint]).unwrap();
    let worn = Thing {
        id: 2,
        shape,
        place: Affine3A::IDENTITY,
        materials: vec![],
        bend: Some(Bend { first: 0, cage: None, wrinkles: None }),
        seen: true,
        shadow: true,
        person: true,
    };
    let frame = |eye: Vec3, to: Vec3| Frame {
        camera: Camera::looking(eye, to, 0.2),
        lamps: vec![lamp(Vec3::new(0.0, 0.0, 2.0), 100.0)],
        things: vec![floor.clone(), worn.clone()],
        bones: vec![Affine3A::IDENTITY],
        ..Default::default()
    };
    near(room.middle(&frame(Vec3::new(0.0, -2.0, 2.5), Vec3::new(0.0, 0.0, 1.005)), 1), 0.5 / std::f32::consts::PI * 100.0 / 0.995f32.powi(2), 0.06);
    let dark = room.middle(&frame(Vec3::new(0.0, -3.0, 0.8), Vec3::ZERO), 1);
    assert!(dark.max_element() < 0.1, "{dark} reaches the floor under it");
}

/// Whoever comes too near the eye fades, and thin cloth goes along with her. It is drawn after everything else, so it once stayed behind.
#[test]
fn cloth_that_one_sees_through_fades_with_whoever_wears_it() {
    let Some(mut room) = Room::new(Settle::Patience(64)) else { return };
    let floor = room.stand("floor", &[(Vec3::new(0.0, 0.0, -0.5), Vec3::new(20.0, 20.0, 0.5))], matte(0.6), 1);
    let black = pack::Material {
        kind: "veil".into(),
        values: BTreeMap::from([
            ("color".into(), vec![0.0; 3]),
            ("rough".into(), vec![1.0]),
            ("specular".into(), vec![0.0]),
            ("weave".into(), vec![0.0]),
            ("denier".into(), vec![60.0]),
        ]),
        ..Default::default()
    };
    // Small and right before the eye, because her shadow stays, and it may not lie on what is measured.
    let tights = Thing { shadow: false, person: true, ..room.stand("tights", &[(Vec3::new(0.0, -2.7, 2.7), Vec3::new(0.1, 0.1, 0.005))], black, 2) };
    let mut frame =
        Frame { camera: Camera::looking(Vec3::new(0.0, -3.0, 3.0), Vec3::ZERO, 0.4), things: vec![floor, tights], sky: Vec3::ONE, ..Default::default() };
    let worn = room.middle(&frame, 1).x;
    assert!(worn < 0.5, "nobody sees the tights: {worn}");
    frame.fades = vec![(2..3, 0.5)];
    let half = room.middle(&frame, 1).x;
    frame.fades = vec![(2..3, 1.0)];
    let gone = room.middle(&frame, 1);
    println!("tights before a floor of 0.6: {worn} worn, {half} half gone, {gone} gone");
    near(gone, 0.6, 0.03);
    assert!(half > worn + 0.02 && half < 0.6 - 0.02, "{worn}, {half}");
}

/// A skirt that nearly touches her thigh still has her tights under it. The lower sheet was once left out there, as a bare patch.
#[test]
fn thin_cloth_close_on_thin_cloth_hides_twice() {
    let Some(mut room) = Room::new(Settle::Patience(64)) else { return };
    let floor = room.stand("floor", &[(Vec3::new(0.0, 0.0, -0.5), Vec3::new(20.0, 20.0, 0.5))], matte(0.6), 1);
    let black = pack::Material {
        kind: "veil".into(),
        values: BTreeMap::from([
            ("color".into(), vec![0.0; 3]),
            ("rough".into(), vec![1.0]),
            ("specular".into(), vec![0.0]),
            ("weave".into(), vec![0.0]),
            ("denier".into(), vec![60.0]),
        ]),
        ..Default::default()
    };
    let mut sheet = |name: &str, up: f32, id| Thing {
        shadow: false,
        person: true,
        ..room.stand(name, &[(Vec3::new(0.0, 0.0, up), Vec3::new(0.5, 0.5, 0.0001))], black.clone(), id)
    };
    let (skirt, tights) = (sheet("skirt", 0.0025, 2), sheet("tights", 0.002, 3));
    // The sheets throw no shadow, so the floor is as light as ever and only what lies over it counts.
    let mut light = |things: Vec<Thing>| {
        room.middle(
            &Frame {
                camera: Camera::looking(Vec3::new(0.0, -3.0, 3.0), Vec3::ZERO, 0.4),
                lamps: vec![lamp(Vec3::new(0.0, 0.0, 2.0), 20.0)],
                things,
                ..Default::default()
            },
            1,
        )
        .x
    };
    let bare = light(vec![floor.clone()]);
    let one = light(vec![floor.clone(), skirt.clone()]);
    let two = light(vec![floor, skirt, tights]);
    println!("a floor of {bare} is {one} under one sheet and {two} under two");
    near(Vec3::splat(two / one), one / bare, 0.1);
    assert!(one < bare * 0.8, "nobody sees the skirt");
}

/// Under an even sky a floor gives back its colour times the sky, whatever the way there.
#[test]
fn a_floor_under_an_even_sky() {
    let Some(mut room) = Room::new(Settle::Patience(64)) else { return };
    let floor = room.stand("floor", &[(Vec3::new(0.0, 0.0, -0.5), Vec3::new(20.0, 20.0, 0.5))], matte(0.6), 1);
    let frame = Frame { camera: Camera::looking(Vec3::new(0.0, -3.0, 3.0), Vec3::ZERO, 0.4), things: vec![floor], sky: Vec3::ONE, ..Default::default() };
    near(room.middle(&frame, 1), 0.6, 0.02);
}

/// Inside a closed box every wall sends back half of what it gets, for ever. The sum of 1 + 1/2 + 1/4 ... is known, so this
/// shows whether light that bounces many times is all there.
#[test]
fn light_bounces_on_in_a_closed_room() {
    let Some(mut room) = Room::new(Settle::Patience(400)) else { return };
    let (r, t) = (2.0, 0.1);
    let walls = [(Vec3::X, 0), (Vec3::NEG_X, 0), (Vec3::Y, 1), (Vec3::NEG_Y, 1), (Vec3::Z, 2), (Vec3::NEG_Z, 2)].map(|(side, axis)| {
        let mut half = Vec3::splat(r + t);
        half[axis] = t / 2.0;
        (side * (r + t / 2.0), half)
    });
    let box_ = room.stand("box", &walls, matte(0.5), 1);
    let frame = Frame {
        camera: Camera::looking(Vec3::new(0.0, -0.5, 0.0), Vec3::new(0.0, 2.0, 0.0), 0.3),
        lamps: vec![lamp(Vec3::ZERO, 10.0)],
        things: vec![box_],
        ..Default::default()
    };
    let light = room.middle(&frame, 1);
    // Straight from the lamp the middle of a wall gets 10 / 4, and on average a wall gets 4 pi 10 over the area of the box.
    let (straight, average) = (2.5, 40.0 * std::f32::consts::PI / 96.0);
    // What comes back after the first bounce is nearly even: 0.5 of the average, again and again.
    let wanted = 0.5 / std::f32::consts::PI * (straight + average * 0.5 / (1.0 - 0.5));
    near(light, wanted, 0.08);
}

/// From one shot to the next, nothing of the first may shine through in the second.
#[test]
fn a_cut_forgets_the_last_shot() {
    for settle in [Settle::Network(Quality::Whole), Settle::Own(Quality::Whole)] {
        let Some(mut room) = Room::new(settle) else { return };
        // A dark floor, and a bright board that hides it from the first camera and not from the second.
        let floor = room.stand("floor", &[(Vec3::new(0.0, 0.0, -0.5), Vec3::new(9.0, 9.0, 0.5))], matte(0.05), 1);
        let board = room.stand("board", &[(Vec3::new(0.0, -2.0, 2.0), Vec3::new(1.5, 0.02, 1.5))], matte(0.9), 2);
        let frame = |eye: Vec3| Frame {
            camera: Camera::looking(eye, Vec3::ZERO, 0.4),
            lamps: vec![lamp(Vec3::new(0.0, -6.0, 4.0), 200.0), lamp(Vec3::new(0.0, 5.0, 4.0), 20.0)],
            things: vec![floor.clone(), board.clone()],
            ..Default::default()
        };
        let (first, second) = (frame(Vec3::new(0.0, -3.0, 3.0)), frame(Vec3::new(0.0, 3.0, 3.0)));
        room.middle(&first, 32);
        let now = room.middle(&second, 6).x;
        let wanted = room.middle(&second, 32).x;
        assert!(now < wanted * 1.2 && now > wanted * 0.8, "{settle:?}: {now} a tenth of a second after the cut, and {wanted} later");
    }
}

/// A rock face with folds in folds, so that every step coarser leaves something out.
fn rock() -> Blobs {
    const SIDE: u32 = 400;
    let mut whole = heaven_bake::blocks::Whole { points: vec![], normals: vec![], tangents: vec![], uv: vec![], triangles: vec![] };
    for (x, z) in (0..=SIDE).flat_map(|z| (0..=SIDE).map(move |x| (x, z))) {
        let mut it = Vec3::new(x as f32 * 0.005 - 1.0, 0.0, z as f32 * 0.005 - 1.0);
        let mut slope = [0.0; 2];
        for fold in 0..5 {
            let (deep, turn) = (0.002 * 2f32.powi(fold), std::f32::consts::TAU / (0.03 * 2f32.powi(fold)));
            let (a, b) = (it.x * turn + fold as f32, it.z * turn);
            it.y += deep * a.sin() * b.sin();
            slope = [slope[0] + deep * turn * a.cos() * b.sin(), slope[1] + deep * turn * a.sin() * b.cos()];
        }
        whole.points.push(it);
        whole.normals.push(Vec3::new(slope[0], -1.0, slope[1]).normalize());
        whole.tangents.push(Vec4::new(1.0, 0.0, 0.0, 1.0));
        whole.uv.push(glam::Vec2::new(it.x, it.z));
    }
    // What goes into blocks turns the other way around.
    let row = SIDE + 1;
    whole.triangles.extend(
        (0..SIDE).flat_map(|z| (0..SIDE).map(move |x| z * row + x)).flat_map(|it| [([it, it + row + 1, it + 1], 0), ([it, it + row, it + row + 1], 0)]),
    );
    let path = std::env::temp_dir().join(format!("heaven-light-{}-rock", std::process::id()));
    let part = pack::MeshPart { slot: "all".into(), first: 0, count: whole.triangles.len() as u32 * 3, casts_shadow: true, ..Default::default() };
    let made = heaven_bake::blocks::cut(&whole);
    heaven_bake::blocks::save(
        &made,
        &path,
        pack::Blocks { stamp: String::new(), parts: vec![part], min: [-1.0, -0.1, -1.0], max: [1.0, 0.1, 1.0], blocks: vec![] },
    )
    .unwrap();
    let blobs = Blobs::open(&path).unwrap();
    std::fs::remove_file(path).unwrap();
    blobs
}

/// The first picture from a new place has its finest shapes, also when it does not say that it is a cut.
#[test]
fn a_cut_shows_the_new_place_at_once() {
    for cut in [true, false] {
        let Some(mut room) = Room::new(Settle::Patience(24)) else { return };
        let board = room.stand("board", &[(Vec3::new(50.0, 0.0, 0.0), Vec3::new(1.5, 0.02, 1.5))], matte(0.9), 1);
        let renderer = room.renderer_mut();
        let paint = renderer.material(matte(0.8));
        let rock = Thing { id: 2, shape: renderer.blocks(rock(), vec![paint]).unwrap(), ..board.clone() };
        let frame = |at: Vec3, cut: bool| Frame {
            cut,
            camera: Camera::looking(at - Vec3::Y * 3.0, at, 0.95),
            lamps: vec![lamp(at + Vec3::new(3.0, -2.0, 1.0), 200.0)],
            things: vec![board.clone(), rock.clone()],
            ..Default::default()
        };
        room.middle(&frame(Vec3::X * 50.0, true), 4);
        room.middle(&frame(Vec3::ZERO, cut), 1);
        let first = {
            let (gpu, renderer) = room.parts();
            renderer.read_light(gpu).unwrap()
        };
        room.middle(&frame(Vec3::ZERO, false), 6);
        let later = {
            let (gpu, renderer) = room.parts();
            renderer.read_light(gpu).unwrap()
        };
        let sum = |all: &[[f32; 4]]| all.iter().map(|it| it[0]).sum::<f32>();
        let apart = first.iter().zip(&later).map(|(a, b)| (a[0] - b[0]).abs()).sum::<f32>() / sum(&later);
        // Noise alone makes 5%, and the coarse shape 17%.
        assert!(sum(&later) > 0.0 && apart < 0.09, "the first picture is {:.0}% apart from the later ones, cut {cut}", apart * 100.0);
    }
}

/// Somebody who steps out of the dark is lit at once. A memory that does not notice would keep her face black.
#[test]
fn light_that_changes_is_followed() {
    for settle in [Settle::Network(Quality::Whole), Settle::Own(Quality::Whole)] {
        let Some(mut room) = Room::new(settle) else { return };
        let floor = room.stand("floor", &[(Vec3::new(0.0, 0.0, -0.5), Vec3::new(9.0, 9.0, 0.5))], matte(0.5), 1);
        // Several lamps, because one alone brings no noise and is easy.
        let frame = |power: f32| Frame {
            camera: Camera::looking(Vec3::new(0.0, -3.0, 3.0), Vec3::ZERO, 0.4),
            lamps: vec![lamp(Vec3::new(0.0, 0.0, 2.0), power), lamp(Vec3::new(2.0, 1.0, 2.0), 2.0), lamp(Vec3::new(-2.0, 1.0, 1.0), 1.0)],
            things: vec![floor.clone()],
            ..Default::default()
        };
        room.middle(&frame(1.0), 48);
        let soon = room.middle(&frame(20.0), 6).x;
        let bright = room.middle(&frame(20.0), 48).x;
        room.middle(&frame(1.0), 6);
        let dark = room.middle(&frame(1.0), 1).x;
        let wanted = room.middle(&frame(1.0), 48).x;
        eprintln!("{settle:?}: {soon:.4} on the way to {bright:.4}, and back {dark:.4} on the way to {wanted:.4}");
        assert!(soon > bright * 0.75, "{settle:?}: {soon} a tenth of a second after the lamp went on, and {bright} later");
        assert!(dark < wanted * 2.0, "{settle:?}: {dark} a tenth of a second after it went out, and {wanted} later");
    }
}

/// Mist in front of the open sky is one dot of light for each pixel, so only many pictures together make it smooth.
#[test]
fn mist_before_the_sky_gets_calm() {
    let haze = heaven_render::Haze { at: Vec3::new(0.0, 0.0, -5.0), radius: 5.0, height: 10.0, density: 0.05, color: Vec3::ONE };
    let frame = Frame {
        camera: Camera::looking(Vec3::new(0.0, -8.0, 0.0), Vec3::ZERO, 0.4),
        lamps: vec![lamp(Vec3::new(0.0, 0.0, 3.0), 100.0)],
        hazes: vec![haze],
        ..Default::default()
    };
    // How far a pixel is from the one beside it, as a share of the light.
    let rough = |settle, times| {
        let mut room = Room::new(settle)?;
        let mean = room.middle(&frame, times).x;
        let (gpu, renderer) = room.parts();
        let light = renderer.read_light(gpu).unwrap();
        let apart: f32 = (60..84).flat_map(|y| (116..140).map(move |x| y * 256 + x)).map(|at| (light[at][0] - light[at + 1][0]).abs()).sum();
        Some(apart / 576.0 / mean)
    };
    let (Some(first), Some(later)) = (rough(Settle::Own(Quality::Whole), 1), rough(Settle::Own(Quality::Whole), 48)) else { return };
    eprintln!("{first} at first, {later} later, {:?} in truth", rough(Settle::Patience(1000), 1));
    assert!(later < first * 0.7, "{first} at first and {later} later");
}

/// An even block of smoke with sharp sides.
fn smoke(middle: Vec3, half: Vec3, thick: f32, color: f32, casts: bool) -> Smoke {
    Smoke {
        id: 9,
        billow: Billow::Room { middle, half, yaw: 0.0, edge: 0.004, thick, drift: Vec3::ZERO },
        color: Vec3::splat(color),
        forward: 0.0,
        grain: 1.0,
        torn: 0.0,
        turns: 0.0,
        quick: 0.0,
        phase: 0.0,
        seed: 0.3,
        lamps: 1.0,
        beams: 1.0,
        casts,
        near: 0.0,
    }
}

/// Black smoke before a floor takes away what it says, and so does smoke between a lamp and the floor.
#[test]
fn smoke_takes_light_away() {
    for settle in [Settle::Patience(64), Settle::Network(Quality::Quality), Settle::Own(Quality::Quality)] {
        let Some(mut room) = Room::new(settle) else { return };
        let floor = room.stand("floor", &[(Vec3::new(0.0, 0.0, -0.5), Vec3::new(20.0, 20.0, 0.5))], matte(0.5), 1);
        let mut frame = Frame {
            camera: Camera::looking(Vec3::new(0.0, -3.0, 3.0), Vec3::ZERO, 0.4),
            lamps: vec![lamp(Vec3::new(0.0, 0.0, 2.0), 100.0)],
            things: vec![floor],
            ..Default::default()
        };
        let (times, clear) = (if matches!(settle, Settle::Patience(_)) { 1 } else { 48 }, 0.5 / std::f32::consts::PI * 25.0);
        // The view goes through half a metre of it at a slant.
        frame.smoke = vec![smoke(Vec3::new(0.0, -2.0, 2.0), Vec3::new(1.0, 1.0, 0.25), 1.2, 0.0, false)];
        near(room.middle(&frame, times), clear * (-1.2 * 0.5 * 2f32.sqrt()).exp(), 0.05);
        frame.smoke = vec![smoke(Vec3::new(0.0, 0.0, 1.2), Vec3::new(0.3, 0.3, 0.2), 2.0, 0.0, true)];
        near(room.middle(&frame, times), clear * (-2.0f32 * 0.4).exp(), 0.06);
        // Air that keeps clear around the eye takes nothing from what stands close.
        frame.smoke = vec![Smoke { near: 4.5, ..smoke(Vec3::new(0.0, -2.0, 2.0), Vec3::new(1.0, 1.0, 0.25), 1.2, 0.0, false) }];
        near(room.middle(&frame, times), clear, 0.05);
    }
}

/// White smoke in the dark gives back a part of what a lamp far away sends there, the same to all sides.
#[test]
fn smoke_is_lit_by_a_lamp() {
    let Some(mut room) = Room::new(Settle::Patience(32)) else { return };
    let floor = room.stand("floor", &[(Vec3::new(0.0, 0.0, -9.5), Vec3::new(20.0, 20.0, 0.5))], matte(0.0), 1);
    let mut frame = Frame {
        camera: Camera::looking(Vec3::new(0.0, -6.0, 0.0), Vec3::ZERO, 0.2),
        lamps: vec![Lamp { shadow: false, ..lamp(Vec3::new(0.0, 0.0, 20.0), 4000.0) }],
        things: vec![floor],
        ..Default::default()
    };
    frame.smoke = vec![smoke(Vec3::ZERO, Vec3::splat(0.5), 0.7, 1.0, false)];
    let wanted = 10.0 / (4.0 * std::f32::consts::PI) * (1.0 - (-0.7f32).exp());
    near(room.middle(&frame, 1), wanted, 0.06);
    // And nothing when there is something before it.
    let plate = room.stand("plate", &[(Vec3::new(0.0, -2.0, 0.0), Vec3::new(1.0, 0.01, 1.0))], matte(0.0), 2);
    frame.things.push(plate);
    let light = room.middle(&frame, 1);
    assert!(light.max_element() < wanted * 0.01, "{light}");
}

/// Haze around somebody who walks goes along in steps. What was known of its light goes along with it, and is not asked all over again:
/// the lamp is out by then, so whoever asks finds nothing.
#[test]
fn light_in_smoke_goes_along() {
    let Some(mut room) = Room::new(Settle::Own(Quality::Whole)) else { return };
    let floor = room.stand("floor", &[(Vec3::new(0.0, 0.0, -9.5), Vec3::new(20.0, 20.0, 0.5))], matte(0.0), 1);
    let mut frame = Frame {
        camera: Camera::looking(Vec3::new(0.0, -6.0, 0.0), Vec3::ZERO, 0.2),
        lamps: vec![Lamp { shadow: false, ..lamp(Vec3::new(0.0, 0.0, 20.0), 4000.0) }],
        things: vec![floor],
        ..Default::default()
    };
    frame.smoke = vec![smoke(Vec3::ZERO, Vec3::ONE, 0.35, 1.0, false)];
    let wanted = room.middle(&frame, 40);
    assert!(wanted.min_element() > 0.2, "{wanted}");
    frame.lamps.clear();
    frame.smoke = vec![smoke(Vec3::X * 0.25, Vec3::ONE, 0.35, 1.0, false)];
    near(room.middle(&frame, 1) / wanted, 1.0, 0.08);
    // It is no memory for ever.
    let light = room.middle(&frame, 600);
    assert!(light.max_element() < wanted.max_element() * 0.05, "{light}");
}

/// A thick snowfall shows in the light of a lamp, and not under a roof.
#[test]
fn flakes_fall_under_the_open_sky() {
    let Some(mut room) = Room::new(Settle::Patience(2)) else { return };
    let floor = room.stand("floor", &[(Vec3::new(0.0, 0.0, -9.5), Vec3::new(40.0, 40.0, 0.5))], matte(0.0), 1);
    let mut frame = Frame {
        camera: Camera::looking(Vec3::new(0.0, -6.0, 0.0), Vec3::ZERO, 0.6),
        lamps: vec![lamp(Vec3::new(0.0, -2.0, 3.0), 4000.0)],
        things: vec![floor],
        ..Default::default()
    };
    // Fat ones that stand still, so many that they fill the middle of the picture.
    frame.flakes = vec![Flakes {
        fall: Vec3::NEG_Z,
        middle: Vec3::ZERO,
        size: Vec3::new(18.0, 18.0, 9.0),
        went: Vec3::ZERO,
        eye: Vec3::ZERO,
        many: 60.0,
        wide: [0.3, 0.4],
        swirl: 0.0,
        gusts: 0.0,
        thick: 1.0,
        shutter: 0.0,
        longest: 0.0,
        color: Vec3::ONE,
        people: vec![],
    }];
    let open = room.middle(&frame, 1).max_element();
    let roof = room.stand("roof", &[(Vec3::new(0.0, 0.0, 9.0), Vec3::new(40.0, 40.0, 0.1))], matte(0.0), 2);
    frame.things.push(roof);
    let under = room.middle(&frame, 1).max_element();
    assert!(open > 0.5 && under < open * 0.01, "{open} in the open and {under} under a roof");
}

/// An even sky without a sun, as bright as this.
fn outside(bright: f32, stops: f32, day: f32) -> Outside {
    Outside {
        toward: Vec3::Z,
        light: Vec3::ZERO,
        share: 1.0,
        cover: 1.0,
        zenith: Vec3::splat(bright),
        horizon: Vec3::splat(bright),
        stars: 0.0,
        moon_way: Vec3::Z,
        moon: 0.0,
        scale: 1.0,
        blown: Vec2::ZERO,
        rain: 0.0,
        wet: 0.0,
        pools: 0.0,
        lamps: 0.0,
        windows: 0.0,
        stops,
        filter: 1.0,
        day,
        patience: 128.0,
    }
}

/// From noon to night in one step, in the same view: nothing of the old sky, of what bounced or of what the eye got used to may stay.
#[test]
fn another_hour_at_once_is_there_in_the_next_picture() {
    for settle in [Settle::Network(Quality::Quality), Settle::Own(Quality::Quality)] {
        let Some(mut room) = Room::new(settle) else { return };
        let floor = room.stand("floor", &[(Vec3::new(0.0, 0.0, -0.5), Vec3::new(20.0, 20.0, 0.5))], matte(0.6), 1);
        let mut frame = Frame {
            camera: Camera::looking(Vec3::new(0.0, -3.0, 3.0), Vec3::ZERO, 0.4),
            things: vec![floor],
            outside: Some(outside(8.0, -2.0, 1.0)),
            ..Default::default()
        };
        let noon = room.middle(&frame, 60);
        (frame.outside, frame.jumps) = (Some(outside(0.4, 0.0, 0.0)), 1);
        let first = room.middle(&frame, 3);
        // As after a cut to the same hour. The first pictures of our own way are a third too bright then, whatever the sky is.
        frame.cut = true;
        room.middle(&frame, 1);
        frame.cut = false;
        let cut = room.middle(&frame, 2);
        assert!(noon.min_element() > cut.max_element() * 1.5, "{noon} and {cut}");
        assert!((first / cut - 1.0).abs().max_element() < 0.05, "{settle:?}: {first} right after it, and {cut} after a cut");
    }
}

/// Somebody who steps out of the noon into a room without a window sees it as bright as at any other hour.
#[test]
fn a_room_without_a_window_does_not_know_that_it_is_noon() {
    let Some(mut room) = Room::new(Settle::Own(Quality::Whole)) else { return };
    let floor = room.stand("floor", &[(Vec3::new(0.0, 0.0, -0.5), Vec3::new(40.0, 40.0, 0.5))], matte(0.5), 1);
    // Walls and a roof around the lamp, twenty metres aside.
    let (at, wide) = (Vec3::new(20.0, 0.0, 2.0), 3.0);
    let walls = room.stand(
        "walls",
        &[
            (at + Vec3::X * wide, Vec3::new(0.1, wide, 2.2)),
            (at - Vec3::X * wide, Vec3::new(0.1, wide, 2.2)),
            (at + Vec3::Y * wide, Vec3::new(wide, 0.1, 2.2)),
            (at - Vec3::Y * wide, Vec3::new(wide, 0.1, 2.2)),
            (at + Vec3::Z * 2.0, Vec3::new(wide, wide, 0.1)),
        ],
        matte(0.0),
        2,
    );
    let inside = Camera::looking(Vec3::new(20.0, -2.0, 2.0), Vec3::new(20.0, 0.0, 0.0), 0.4);
    let mut frame = Frame { camera: inside, lamps: vec![lamp(Vec3::new(20.0, 0.0, 3.0), 100.0)], things: vec![floor, walls], ..Default::default() };
    let wanted = room.middle(&frame, 48);
    // Noon outside first, until the eye got used to it.
    frame.camera = Camera::looking(Vec3::new(-10.0, -3.0, 3.0), Vec3::new(-10.0, 0.0, 0.0), 0.4);
    frame.outside = Some(outside(8.0, -2.0, 1.0));
    room.middle(&frame, 240);
    (frame.camera, frame.cut) = (inside, true);
    room.middle(&frame, 1);
    frame.cut = false;
    let light = room.middle(&frame, 47);
    assert!((light / wanted - 1.0).abs().max_element() < 0.06, "{light} is not {wanted}");
    // Also in the very first picture, which is only a little noisy.
    frame.camera = Camera::looking(Vec3::new(-10.0, -3.0, 3.0), Vec3::new(-10.0, 0.0, 0.0), 0.4);
    room.middle(&frame, 240);
    (frame.camera, frame.cut) = (inside, true);
    let first = room.middle(&frame, 1);
    assert!((first / wanted - 1.0).abs().max_element() < 0.25, "{first} in the first picture is not {wanted}");
}

/// By day dark stone in the shade gives back more of the light of the sky than it was painted with, and pale stone does not. In the
/// night both are as they were painted.
#[test]
fn dark_stone_is_paler_by_day() {
    let seen = |color: f32, day: f32| -> Option<f32> {
        let mut room = Room::new(Settle::Patience(64))?;
        let floor = room.stand("floor", &[(Vec3::new(0.0, 0.0, -0.5), Vec3::new(20.0, 20.0, 0.5))], matte(color), 1);
        let mut frame = Frame { camera: Camera::looking(Vec3::new(0.0, -3.0, 3.0), Vec3::ZERO, 0.4), things: vec![floor], ..Default::default() };
        frame.outside = Some(outside(1.0, 0.0, day));
        Some(room.middle(&frame, 2).x)
    };
    let (Some(night), Some(day)) = (seen(0.04, 0.0), seen(0.04, 1.0)) else { return };
    assert!((day / night) > 2.0 && (day / night) < 3.6, "{day} and {night}");
    let (night, day) = (seen(0.5, 0.0).unwrap(), seen(0.5, 1.0).unwrap());
    assert!((day / night - 1.0).abs() < 0.05, "{day} and {night}");
}

/// A sky and smoke that nobody sees any more do not stay on the card.
#[test]
fn a_sky_and_smoke_give_their_memory_back() {
    let Some(mut room) = Room::fresh(Settle::Own(Quality::Performance)) else { return };
    let floor = room.stand("floor", &[(Vec3::new(0.0, 0.0, -0.5), Vec3::new(20.0, 20.0, 0.5))], matte(0.5), 1);
    let plain = Frame {
        camera: Camera::looking(Vec3::new(0.0, -3.0, 3.0), Vec3::ZERO, 0.4),
        lamps: vec![lamp(Vec3::new(0.0, 0.0, 2.0), 100.0)],
        things: vec![floor],
        ..Default::default()
    };
    let draw = |room: &mut Room, frame: &Frame, times: u32| {
        let (gpu, renderer) = room.parts();
        for _ in 0..times {
            renderer.draw(gpu, frame).unwrap();
        }
        gpu.idle();
        gpu.memory() >> 20
    };
    draw(&mut room, &plain, 5);
    let airy =
        Frame { outside: Some(outside(1.0, 0.0, 1.0)), smoke: vec![smoke(Vec3::new(0.0, -2.0, 2.0), Vec3::splat(0.5), 1.0, 1.0, false)], ..plain.clone() };
    let full = draw(&mut room, &airy, 5);
    let rested = draw(&mut room, &plain, 620);
    assert!(rested + 30 <= full, "{full} MB with a sky and smoke, and {rested} MB long after");
    // And it is there again when somebody asks for it.
    assert!(draw(&mut room, &airy, 5) >= full - 2);
}

/// A dim pilot stays on in a small room. Switching the main lamps off and on must change the indirect light too,
/// while the camera and its reconstruction history stay in place.
#[test]
fn the_room_goes_dark_with_its_lamps() {
    // A sky that nobody in the room sees changes nothing about that, whatever the hour is.
    let skies = [None, Some(outside(0.02, 0.0, 0.0)), Some(outside(8.0, 0.0, 1.0))];
    for (settle, sky) in [Settle::Network(Quality::Whole), Settle::Own(Quality::Whole)].into_iter().flat_map(|it| skies.map(|sky| (it, sky))) {
        let Some(mut room) = Room::new(settle) else { return };
        let walls = [Vec3::X, Vec3::NEG_X, Vec3::Y, Vec3::NEG_Y, Vec3::Z, Vec3::NEG_Z].map(|side| (side * 2.05, Vec3::splat(2.1) - side.abs() * 2.05));
        let mut frame = Frame {
            camera: Camera::looking(Vec3::new(0.0, -0.5, 0.0), Vec3::new(0.0, 2.0, 0.0), 0.3),
            lamps: vec![lamp(Vec3::ZERO, 0.01), lamp(Vec3::Z, 0.0)],
            things: vec![room.stand("room", &walls, matte(0.6), 1)],
            outside: sky,
            ..Default::default()
        };
        let dark = room.middle(&frame, 48).x;
        frame.lamps[1].power = Vec3::splat(10.0);
        let on = room.middle(&frame, 6).x;
        let bright = room.middle(&frame, 96).x;
        frame.lamps[1].power = Vec3::ZERO;
        let off = room.middle(&frame, 6).x;
        // The local reconstruction keeps its own moving average of the image. Let that finish
        // changing, but require most of the fall in the first six frames in either renderer.
        let network = matches!(settle, Settle::Network(_)) && room.renderer().has_network();
        let settled = if network { off } else { room.middle(&frame, 12).x };
        eprintln!("{settle:?}, {} by day: dark {dark}, on {on}, bright {bright}, off {off}, settled {settled}", sky.map_or(-1.0, |it| it.day));
        assert!(bright > dark * 100.0);
        assert!(off < dark + 0.16 * bright, "reflected light still visible after six frames");
        assert!(settled < dark + 0.01 * bright, "the wall should return to pilot light alone");
        assert!(on > 0.65 * bright && on < 1.3 * bright);
    }
}

/// 150 tiles separated by seams narrower than one input pixel. A white light and grey
/// surroundings make R-G an exact projection on the colour step, even at partial coverage.
fn tiles(settle: Settle, preset: DlssPreset, repaint: bool) -> Option<(f32, f32)> {
    let mut room = if preset == DlssPreset::Default { Room::new(settle)? } else { Room::fresh(settle)? };
    let mut red = matte(0.5);
    red.values.insert("color".into(), vec![0.7, 0.3, 0.5]);
    let grid =
        (0..150).map(|i| (Vec3::new((i % 15) as f32 * 0.17 - 1.19, 0.0, (i / 15) as f32 * 0.17 - 0.765), Vec3::new(0.078, 0.01, 0.078))).collect::<Vec<_>>();
    let mut tiles = room.stand("tiles", &grid, matte(0.5), 1);
    let paint = room.renderer_mut().material(red);
    tiles.materials.push(paint);
    let wall = room.stand("wall", &[(Vec3::Y * 0.2, Vec3::new(4.0, 0.01, 2.0))], matte(0.12), 2);
    let strips = (0..8).map(|i| (Vec3::new(1.5 + i as f32 * 0.06, 0.0, 0.0), Vec3::new(0.017, 0.01, 0.9))).collect::<Vec<_>>();
    let still = room.stand("strips", &strips, matte(0.65), 3);
    let sun = Lamp { kind: LampKind::Sun, ahead: Vec3::Y, radius: 0.01, ..lamp(Vec3::ZERO, std::f32::consts::PI) };
    let frame = Frame {
        camera: Camera::looking(-4.0 * Vec3::Y, Vec3::ZERO, 2.0 * 0.5f32.atan()),
        lamps: vec![sun],
        things: vec![tiles, wall, still],
        ..Default::default()
    };
    let (gpu, renderer) = room.parts();
    renderer.straight = true;
    if preset != DlssPreset::Default {
        renderer.set_dlss_preset(preset).unwrap();
    }
    for _ in 0..48 {
        renderer.draw(gpu, &frame).unwrap();
    }
    eprintln!("{}", renderer.settles());
    let mut previous = renderer.read_light(gpu).unwrap();
    assert!(previous.iter().filter(|p| p[0] - p[1] > 0.3).count() > 8000);
    if repaint {
        renderer.repaint(paint, matte(0.5));
    }
    let mut drift = 0.0;
    let mut worst = 0.0f32;
    for i in 1..=32 {
        renderer.draw(gpu, &frame).unwrap();
        let now = renderer.read_light(gpu).unwrap();
        if repaint && i == 2 {
            // Dropping the tiles entirely would also give zero chroma.
            assert!(now.iter().filter(|p| p[0] > 0.35 && p[1] > 0.35).count() > 8000);
        }
        let mut peak = 0.0f32;
        for (index, (a, b)) in now.iter().zip(&previous).enumerate() {
            assert!(a[..3].iter().all(|c| c.is_finite()));
            if i <= 8 && index % 256 >= 224 {
                drift += (0..3).map(|c| (a[c] - b[c]).abs()).sum::<f32>();
            }
            peak = peak.max((a[0] - a[1]) / 0.4);
        }
        if i >= 2 {
            worst = worst.max(peak);
        }
        previous = now;
    }
    Some((worst, drift / (32.0 * 144.0 * 3.0 * 8.0)))
}

#[test]
fn repaint_drops_only_the_old_colour() {
    let mut failures = vec![];
    for (settle, preset) in [
        (Settle::Own(Quality::Quality), DlssPreset::Default),
        (Settle::Network(Quality::Quality), DlssPreset::E),
        (Settle::Network(Quality::Quality), DlssPreset::Default),
        (Settle::Network(Quality::Quality), DlssPreset::F),
        (Settle::Network(Quality::Quality), DlssPreset::D),
    ] {
        let Some((_, control)) = tiles(settle, preset, false) else { return };
        let (residual, drift) = tiles(settle, preset, true).unwrap();
        eprintln!("{settle:?} {preset:?}: worst old colour {residual}, still strip {drift} (control {control})");
        // A global cut raises still-strip drift ~7x and unpatched DLSS leaves ~0.95 residual; local rejection stays well below 0.06 and 1.4x.
        if !(residual <= 0.06 && drift <= 1.4 * control) {
            failures.push((settle, preset, residual, drift, control));
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
}

/// Only the mirror sees the luminous panel behind the camera. The mirror's own material stays the same.
#[test]
fn repaint_also_reaches_a_reflection_after_keep() {
    for settle in [Settle::Own(Quality::Quality), Settle::Network(Quality::Quality)] {
        let Some(mut room) = Room::new(settle) else { return };
        let mut silver = matte(1.0);
        silver.values.insert("rough".into(), vec![0.03]);
        silver.values.insert("metal".into(), vec![1.0]);
        let half = Vec3::new(12.0, 0.01, 12.0);
        let mirror = room.stand("mirror", &[(Vec3::ZERO, half)], silver, 1);
        let mut panel = room.stand("panel", &[(-5.0 * Vec3::Y, half)], matte(0.0), 2);
        let mut grey = matte(0.5);
        grey.values.insert("glow_low".into(), vec![1.0]);
        grey.values.insert("glow_high".into(), vec![1.0]);
        let mut red = grey.clone();
        red.values.insert("color".into(), vec![0.9, 0.1, 0.5]);
        let paint = room.renderer_mut().material(red);
        panel.materials.push(paint);
        let frame = Frame { camera: Camera::looking(-4.0 * Vec3::Y, Vec3::ZERO, 0.6), things: vec![mirror, panel], stationary: true, ..Default::default() };
        let before = room.middle(&frame, 48);
        assert!(before.x - before.y > 0.5, "{settle:?}: {before}");
        let (gpu, renderer) = room.parts();
        renderer.repaint(paint, grey);
        renderer.draw(gpu, &Frame { base: heaven_render::Base::Keep, ..Default::default() }).unwrap();
        let now = room.middle(&frame, 2);
        assert!(now.y > 0.35 && (now.x - now.y).abs() <= 0.05 * (before.x - before.y), "{settle:?}: {before} -> {now}");
    }
}

#[derive(Clone, Copy)]
enum Change {
    None,
    Unused,
    Fade,
    Swap,
    FullFade,
}

/// A high-contrast, sloping foreground edge in front of a wall. Only red and green on
/// the wall vary. Even blue samples at the edge have the same input in both runs.
fn behind(settle: Settle, moving: bool, change: Change) -> Option<Vec<Vec<[f32; 4]>>> {
    let mut room = Room::new(settle)?;
    let mut wall = room.stand("back", &[(Vec3::ZERO, Vec3::new(4.0, 0.01, 2.0))], matte(0.1), 1);
    let mut paint = matte(0.1);
    paint.values.insert("color".into(), vec![0.7, 0.3, 0.1]);
    let id = room.renderer_mut().material(paint.clone());
    wall.materials.push(id);
    let bars = (0..5).map(|i| (Vec3::X * (i as f32 - 2.0) * 0.5, Vec3::new(0.15, 0.001, 2.0))).collect::<Vec<_>>();
    let mut front = room.stand("front", &bars, matte(0.9), 2);
    front.place.matrix3.z_axis.x = 0.125;
    front.place.translation.y = -0.8;
    let sun = Lamp { kind: LampKind::Sun, ahead: Vec3::Y, radius: 0.01, ..lamp(Vec3::ZERO, std::f32::consts::PI) };
    let mut frame =
        Frame { camera: Camera::looking(-4.0 * Vec3::Y, Vec3::ZERO, 2.0 * 0.5f32.atan()), lamps: vec![sun], things: vec![wall, front], ..Default::default() };
    let (gpu, renderer) = room.parts();
    renderer.straight = true;
    for _ in 0..48 {
        renderer.draw(gpu, &frame).unwrap();
    }
    let mut frames = vec![];
    for i in 1..=if matches!(change, Change::FullFade) { 62 } else { 12 } {
        if moving {
            frame.things[1].place.translation.x = i as f32 * 0.01;
        }
        match change {
            Change::None => (),
            Change::Unused => {
                // With no roughness texture this parameter is ignored by Plain.
                paint.values.insert("rough_times".into(), vec![i as f32 * 0.02]);
                renderer.repaint(id, paint.clone());
            }
            Change::Fade | Change::Swap | Change::FullFade => {
                let t = i.min(50) as f32 / 50.0;
                paint.values.insert("color".into(), vec![0.7 - 0.5 * t, 0.3 + 0.5 * t, 0.1]);
                if matches!(change, Change::Swap) {
                    frame.things[0].materials[0] = renderer.material(paint.clone());
                } else {
                    renderer.repaint(id, paint.clone());
                }
            }
        }
        renderer.draw(gpu, &frame).unwrap();
        frames.push(renderer.read_light(gpu).unwrap());
    }
    Some(frames)
}

#[test]
fn repaint_unused_parameter_preserves_picture() {
    for settle in [Settle::Own(Quality::Quality), Settle::Network(Quality::Quality)] {
        let Some(control) = behind(settle, true, Change::None) else { return };
        let repainted = behind(settle, true, Change::Unused).unwrap();
        let different = control.iter().flatten().zip(repainted.iter().flatten()).filter(|(a, b)| a[..3] != b[..3]).count();
        eprintln!("{settle:?}: {different} changed pixels");
        assert_eq!(different, 0, "{settle:?}");
    }
}

#[test]
fn repaint_behind_keeps_foreground_detail() {
    let mut failures = vec![];
    for settle in [Settle::Own(Quality::Quality), Settle::Network(Quality::Quality)] {
        for moving in [false, true] {
            let Some(control) = behind(settle, moving, Change::None) else { return };
            let swapped = behind(settle, moving, Change::Swap).unwrap();
            let repainted = behind(settle, moving, Change::Fade).unwrap();
            let mut natural = 0;
            let mut added = 0;
            let mut worst = 0.0f32;
            let mut peak = 0.0f32;
            let mut over = 0;
            for (i, (a, b)) in control.iter().zip(&repainted).enumerate() {
                // At a depth of 3.2 m the bars are 24 pixels wide and 40 apart.
                let shift = if moving { (i + 1) as f32 * 0.8 } else { 0.0 };
                for y in 8..136 {
                    for x in 24..232 {
                        let dx = x as f32 + 0.5 - 128.0 - shift - (71.5 - y as f32) * 0.125;
                        let center = (dx / 40.0).round().clamp(-2.0, 2.0) * 40.0;
                        if (dx - center).abs() > 10.5 {
                            continue;
                        }
                        let error = (a[256 * y + x][2] - b[256 * y + x][2]).abs();
                        let noise = (a[256 * y + x][2] - swapped[i][256 * y + x][2]).abs();
                        if noise > 15.0 / 255.0 {
                            natural += 1;
                        }
                        let extra = (b[256 * y + x][2] - swapped[i][256 * y + x][2]).abs();
                        worst = worst.max(extra);
                        if extra > 15.0 / 255.0 {
                            added += 1;
                        }
                        peak = peak.max(error);
                        if error > 15.0 / 255.0 {
                            over += 1;
                        }
                    }
                }
            }
            eprintln!("{settle:?} moving={moving}: foreground peak {peak}, {over} over 15/255. No repaint {natural}, added {added} peak {worst}");
            if over > 0 {
                failures.push((settle, moving, over));
            }
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
}

#[test]
fn repaint_follows_a_one_second_fade() {
    let mut failures = vec![];
    for settle in [Settle::Own(Quality::Quality), Settle::Network(Quality::Quality)] {
        let Some(frames) = behind(settle, false, Change::FullFade) else { return };
        let mut worst = 0.0f32;
        for (i, picture) in frames.iter().enumerate() {
            let t = (i + 1).min(50) as f32 / 50.0;
            let mut measured = 0.0;
            for y in 40..104 {
                for x in 4..16 {
                    let p = picture[y * 256 + x];
                    measured += p[0] - p[1];
                }
            }
            worst = worst.max((measured / (12.0 * 64.0) - (0.4 - t)).abs());
        }
        eprintln!("{settle:?}: worst fade error {worst}");
        if worst > 0.05 {
            failures.push((settle, worst));
        }
    }
    assert!(failures.is_empty(), "{failures:?}");
}

/// A room with fine slats and one lamp, seen from two sides.
fn slats(room: &mut Room) -> (Frame, Camera) {
    let walls = [
        (Vec3::new(0.0, 0.0, -0.1), Vec3::new(5.0, 5.0, 0.1)),
        (Vec3::new(0.0, 0.0, 4.1), Vec3::new(5.0, 5.0, 0.1)),
        (Vec3::new(-5.1, 0.0, 2.0), Vec3::new(0.1, 5.0, 2.0)),
        (Vec3::new(5.1, 0.0, 2.0), Vec3::new(0.1, 5.0, 2.0)),
        (Vec3::new(0.0, -5.1, 2.0), Vec3::new(5.0, 0.1, 2.0)),
        (Vec3::new(0.0, 5.1, 2.0), Vec3::new(5.0, 0.1, 2.0)),
    ];
    let shell = room.stand("shell", &walls, matte(0.3), 1);
    let thin = |side: f32| (0..60).map(move |i| (Vec3::new(i as f32 * 0.12 - 3.54, side * 4.6, 1.6), Vec3::new(0.025, 0.03, 1.2)));
    let slats = room.stand("slats", &thin(1.0).chain(thin(-1.0)).collect::<Vec<_>>(), matte(0.15), 2);
    let from = |side: f32| Camera::looking(Vec3::new(0.0, side * 3.5, 1.7), Vec3::new(0.0, side * -4.0, 1.5), 1.1);
    let frame = Frame { camera: from(1.0), lamps: vec![lamp(Vec3::new(0.0, 0.0, 2.6), 60.0)], things: vec![shell, slats], ..Default::default() };
    (frame, from(-1.0))
}

/// The mean difference between two pictures, as a share of the light in the second one.
fn apart(one: &[[f32; 4]], two: &[[f32; 4]]) -> f32 {
    let (gap, whole) =
        one.iter().zip(two).flat_map(|(a, b)| (0..3).map(move |c| ((a[c] - b[c]).abs(), b[c]))).fold((0.0, 0.0), |(gap, whole), (a, b)| (gap + a, whole + b));
    gap / whole
}

/// The first picture of a shot that was said beforehand is as good as one that stood for as many pictures as were made of it.
#[test]
fn a_cut_that_was_said_beforehand_begins_finished() {
    let Some(mut room) = Room::new(Settle::Network(Quality::Quality)) else { return };
    let (mut frame, there) = slats(&mut room);
    let draw = |room: &mut Room, frame: &Frame, times: u32| {
        let (gpu, renderer) = room.parts();
        for _ in 0..times {
            renderer.draw(gpu, frame).unwrap();
        }
        renderer.read_light(gpu).unwrap()
    };
    let here = frame.camera;
    // What the other shot looks like in the end.
    frame.camera = there;
    draw(&mut room, &frame, 400);
    if !room.renderer().has_network() {
        return;
    }
    let mut calm = vec![[0.0; 4]; 256 * 144];
    for _ in 0..24 {
        for (sum, it) in calm.iter_mut().zip(draw(&mut room, &frame, 1)) {
            (0..4).for_each(|c| sum[c] += it[c] / 24.0);
        }
    }
    // The other shot is drawn in every second picture before the cut.
    const SAID: u32 = 50;
    let mut cut = |said: bool| {
        (frame.camera, frame.cut, frame.next) = (here, true, None);
        draw(&mut room, &frame, 1);
        frame.cut = false;
        draw(&mut room, &frame, 60);
        frame.next = said.then(|| Next { camera: there, fades: vec![] });
        draw(&mut room, &frame, SAID);
        (frame.camera, frame.cut, frame.next) = (there, true, None);
        let first = apart(&draw(&mut room, &frame, 1), &calm);
        frame.cut = false;
        (first, apart(&draw(&mut room, &frame, SAID / 2), &calm))
    };
    let ((bare, stood), (said, _)) = (cut(false), cut(true));
    eprintln!("first picture {bare}, said beforehand {said}, after {} pictures {stood}", SAID / 2);
    assert!(bare > 1.5 * stood, "the shot begins as good without: {bare} against {stood}");
    assert!(said < 1.15 * stood, "{said} is worse than {stood}");
}

/// A board leaves the picture over half a second. Halfway it has no grain, no picture jumps, and its shadow stays on the wall.
#[test]
fn what_leaves_goes_without_a_grain_and_keeps_its_shadow() {
    let Some(mut room) = Room::new(Settle::Network(Quality::Quality)) else { return };
    let wall = room.stand("wall", &[(Vec3::new(0.0, 0.2, 0.0), Vec3::new(8.0, 0.1, 8.0))], matte(0.1), 1);
    let board = room.stand("board", &[(Vec3::new(0.0, -1.5, 0.0), Vec3::new(0.5, 0.01, 0.5))], matte(0.8), 2);
    let mut frame = Frame {
        camera: Camera::looking(Vec3::new(0.0, -5.0, 0.0), Vec3::ZERO, 0.8),
        lamps: vec![lamp(Vec3::new(-3.0, -4.0, 0.0), 60.0)],
        things: vec![wall, board],
        ..Default::default()
    };
    let draw = |room: &mut Room, frame: &Frame, times: u32| {
        let (gpu, renderer) = room.parts();
        for _ in 0..times {
            renderer.draw(gpu, frame).unwrap();
        }
        renderer.read_light(gpu).unwrap()
    };
    // Mean light in a square of the picture, and how much a pixel differs from the four around it.
    let look = |light: &[[f32; 4]], middle: [usize; 2], half: usize| {
        let at = |x: usize, y: usize| light[y * 256 + x][1];
        let (mut mean, mut grain, mut count) = (0.0, 0.0, 0.0);
        for y in middle[1] - half..middle[1] + half {
            for x in middle[0] - half..middle[0] + half {
                mean += at(x, y);
                grain += (at(x, y) - (at(x - 1, y) + at(x + 1, y) + at(x, y - 1) + at(x, y + 1)) / 4.0).abs();
                count += 1.0;
            }
        }
        (mean / count, grain / mean)
    };
    let (on_board, shadow) = ([128, 72], [180, 72]);
    let mut leave = |by_leaving: bool| {
        (frame.leaving, frame.fades, frame.cut) = (vec![], vec![], true);
        draw(&mut room, &frame, 1);
        frame.cut = false;
        let before = draw(&mut room, &frame, 60);
        let (full, mut last, mut grain, mut step) = (look(&before, on_board, 14).0, look(&before, on_board, 14).0, 0.0f32, 0.0f32);
        for i in 1..=25 {
            let gone = vec![(2..3, i as f32 / 25.0)];
            if by_leaving {
                frame.leaving = gone
            } else {
                frame.fades = gone
            };
            let now = look(&draw(&mut room, &frame, 1), on_board, 14);
            grain = grain.max(now.1);
            step = step.max((now.0 - last).abs());
            last = now.0;
        }
        let after = draw(&mut room, &frame, 40);
        let empty = look(&after, on_board, 14).0;
        (grain, step / (full - empty), look(&before, shadow, 5).0, look(&after, shadow, 5).0, full / empty)
    };
    let (dots, soft) = (leave(false), leave(true));
    eprintln!("as fades {dots:?}, leaving {soft:?}");
    let (grain, step, shadow_before, shadow_after, contrast) = soft;
    assert!(contrast > 3.0, "the board is not there at first or still there in the end: {contrast}");
    assert!(grain < 0.01, "a grain of {grain}");
    assert!(step < 0.12, "one picture takes {step} of the whole way");
    near(Vec3::splat(shadow_after), shadow_before, 0.03);
}
