//! Ground that gives way, in pictures. On a machine without a graphics card set HEAVEN_NO_CARD=1.

use std::{
    collections::BTreeMap,
    path::Path,
    sync::{Arc, Mutex, MutexGuard, PoisonError},
};

use glam::{Affine3A, Quat, Vec2, Vec3, Vec4};
use heaven_anim::bed::Bed;
use heaven_asset::{
    Contact, Grain, Grounds, Print, Puff,
    blob::{Blobs, Writer},
    pack,
};
use heaven_gpu::Gpu;
use heaven_render::{Camera, Frame, Lamp, LampKind, Quality, Renderer, Settle, Soft, Thing, clod, dust, scatter};

/// Ground as somebody would model it, in squares of so many metres.
#[derive(Clone, Copy)]
struct Land {
    half: f32,
    many: usize,
    high: fn(Vec2) -> f32,
}

fn flat(_: Vec2) -> f32 {
    0.0
}

fn hill(at: Vec2) -> f32 {
    0.14 * at.y - 0.32 * at.x
}

fn gentle(at: Vec2) -> f32 {
    0.05 * (at.x * 0.5).sin() * (at.y * 0.41).cos()
}

fn rolling(at: Vec2) -> f32 {
    0.16 * (at.x * 0.9 + 0.4).sin() + 0.12 * (at.y * 0.8).cos()
}

/// Sheets of the same land above each other in one shape: how high each lies, and whether it looks up.
fn sheets(land: Land, all: &[(f32, bool)]) -> Blobs {
    let one = ground(land, false);
    let (points, uv, indices) = (one.get::<[f32; 3]>("points").unwrap(), one.get::<[f32; 2]>("uv").unwrap(), one.get::<u32>("indices").unwrap());
    let mut out = Writer::default();
    let points: Vec<Vec3> = all.iter().flat_map(|(up, _)| points.iter().map(|it| Vec3::from(*it) + Vec3::Z * *up)).collect();
    let side = |looks_up: bool| if looks_up { Vec3::Z } else { Vec3::NEG_Z };
    let count = points.len() / all.len();
    let frames: Vec<_> = all.iter().flat_map(|(_, up)| vec![pack::frame(side(*up), Vec4::new(1.0, 0.0, 0.0, 1.0)); count]).collect();
    let indices: Vec<u32> = all
        .iter()
        .enumerate()
        .flat_map(|(at, (_, up))| {
            indices.chunks_exact(3).flat_map(move |it| if *up { [it[0], it[1], it[2]] } else { [it[0], it[2], it[1]] }.map(|it| it + (at * count) as u32))
        })
        .collect();
    out.put("points", "f32x3", &points).put("frames", "u32x2", &frames).put("uv", "f32x2", &uv.repeat(all.len())).put("indices", "u32", &indices);
    let mut about: pack::Mesh = one.header().unwrap();
    about.parts[0].count = indices.len() as u32;
    (about.min[2], about.max[2]) = points.iter().fold((f32::MAX, f32::MIN), |(low, high), it| (low.min(it.z), high.max(it.z)));
    out.memory("mesh", &about).unwrap()
}

/// The same ground as an ordinary shape, or as blocks.
fn ground(land: Land, blocks: bool) -> Blobs {
    let Land { half, many, high } = land;
    let (mut points, mut normals, mut uv, mut indices) = (vec![], vec![], vec![], vec![]);
    for y in 0..=many {
        for x in 0..=many {
            let at = (Vec2::new(x as f32, y as f32) / many as f32 * 2.0 - 1.0) * half;
            let e = 0.01;
            let slope = |way: Vec2| (high(at + way * e) - high(at - way * e)) / (2.0 * e);
            points.push(at.extend(high(at)));
            normals.push(Vec3::new(-slope(Vec2::X), -slope(Vec2::Y), 1.0).normalize());
            uv.push(at);
            if x < many && y < many {
                let row = many as u32 + 1;
                let a = y as u32 * row + x as u32;
                indices.extend(if blocks { [a, a + row + 1, a + 1, a, a + row, a + row + 1] } else { [a, a + 1, a + row + 1, a, a + row + 1, a + row] });
            }
        }
    }
    let along = Vec4::new(1.0, 0.0, 0.0, 1.0);
    let (min, max) = points.iter().fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(low, high), at| (low.min(*at), high.max(*at)));
    let part = pack::MeshPart { slot: "all".into(), first: 0, count: indices.len() as u32, casts_shadow: true, ..Default::default() };
    if !blocks {
        let frames: Vec<_> = normals.iter().map(|it| pack::frame(*it, along)).collect();
        let mut out = Writer::default();
        out.put("points", "f32x3", &points).put("frames", "u32x2", &frames).put("uv", "f32x2", &uv).put("indices", "u32", &indices);
        let about = pack::Mesh { stamp: String::new(), parts: vec![part], min: min.into(), max: max.into(), influences: 0, bones: vec![] };
        return out.memory("mesh", &about).unwrap();
    }
    let whole = heaven_bake::blocks::Whole {
        tangents: vec![along; points.len()],
        points,
        normals,
        uv,
        triangles: indices.chunks_exact(3).map(|it| ([it[0], it[1], it[2]], 0)).collect(),
    };
    let path = std::env::temp_dir().join(format!("heaven-bed-{}", std::process::id()));
    let about = pack::Blocks { stamp: String::new(), parts: vec![part], min: min.into(), max: max.into(), blocks: vec![] };
    heaven_bake::blocks::save(&heaven_bake::blocks::cut(&whole), &path, about).unwrap();
    let blobs = Blobs::open(&path).unwrap();
    std::fs::remove_file(path).unwrap();
    blobs
}

fn paint(kind: &str, values: &[(&str, &[f32])]) -> pack::Material {
    pack::Material {
        kind: kind.into(),
        values: values.iter().map(|(name, it)| ((*name).into(), it.to_vec())).collect::<BTreeMap<_, _>>(),
        ..Default::default()
    }
}

fn matte() -> pack::Material {
    paint("plain", &[("color", &[0.5; 3]), ("rough", &[1.0]), ("specular", &[0.0])])
}

/// DLSS keeps one state for the whole program, so only one room is open at a time.
static TURN: Mutex<()> = Mutex::new(());

struct Room {
    gpu: Gpu,
    renderer: Option<Renderer>,
    size: [u32; 2],
    _turn: Option<MutexGuard<'static, ()>>,
}

impl Room {
    fn new(settle: Settle, size: [u32; 2]) -> Option<Self> {
        if std::env::var_os("HEAVEN_NO_CARD").is_some() {
            return None;
        }
        let turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
        let mut room = Self { gpu: Gpu::new(None).unwrap(), renderer: None, size, _turn: Some(turn) };
        room.open(settle);
        Some(room)
    }

    fn open(&mut self, settle: Settle) {
        let shaders = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders");
        self.renderer = Some(Renderer::new(&mut self.gpu, &shaders, self.size, settle).unwrap());
    }

    /// A wide upright mirror half a metre behind the middle, that looks towards minus Y.
    fn mirror(&mut self, id: u64) -> Thing {
        let points = [(-1.0, 0.02), (1.0, 0.02), (1.0, 1.2), (-1.0, 1.2)].map(|(x, z)| Vec3::new(x, 0.5, z));
        let mut out = Writer::default();
        out.put("points", "f32x3", &points)
            .put("frames", "u32x2", &[pack::frame(Vec3::NEG_Y, Vec4::new(1.0, 0.0, 0.0, 1.0)); 4])
            .put("uv", "f32x2", &[Vec2::ZERO; 4])
            .put("indices", "u32", &[0u32, 1, 2, 0, 2, 3]);
        let part = pack::MeshPart { slot: "all".into(), first: 0, count: 6, casts_shadow: true, ..Default::default() };
        let about = pack::Mesh { stamp: String::new(), parts: vec![part], min: points[0].into(), max: points[2].into(), influences: 0, bones: vec![] };
        let renderer = self.renderer.as_mut().unwrap();
        let paint = renderer.material(paint("plain", &[("color", &[0.95; 3]), ("rough", &[0.03]), ("metal", &[1.0])]));
        let shape = renderer.shape(&mut self.gpu, "mirror", &out.memory("mesh", &about).unwrap(), vec![paint]).unwrap();
        Thing { id, shape, place: Affine3A::IDENTITY, materials: vec![], bend: None, seen: true, shadow: false, person: false }
    }

    fn land(&mut self, land: Land, blocks: bool, material: pack::Material, id: u64) -> Thing {
        let renderer = self.renderer.as_mut().unwrap();
        let paint = renderer.material(material);
        let blobs = ground(land, blocks);
        let shape = if blocks { renderer.blocks(blobs, vec![paint]).unwrap() } else { renderer.shape(&mut self.gpu, "ground", &blobs, vec![paint]).unwrap() };
        Thing { id, shape, place: Affine3A::IDENTITY, materials: vec![], bend: None, seen: true, shadow: true, person: false }
    }

    fn stand(&mut self, blobs: &Blobs, material: pack::Material, id: u64) -> Thing {
        let renderer = self.renderer.as_mut().unwrap();
        let paint = renderer.material(material);
        let shape = renderer.shape(&mut self.gpu, "ground", blobs, vec![paint]).unwrap();
        Thing { id, shape, place: Affine3A::IDENTITY, materials: vec![], bend: None, seen: true, shadow: true, person: false }
    }

    fn draw(&mut self, frame: &Frame) -> Vec<Vec3> {
        let renderer = self.renderer.as_mut().unwrap();
        renderer.draw(&mut self.gpu, frame).unwrap();
        renderer.read_light(&mut self.gpu).unwrap().into_iter().map(|it| Vec4::from(it).truncate()).collect()
    }
}

impl Drop for Room {
    fn drop(&mut self) {
        if let Some(renderer) = self.renderer.take() {
            renderer.close(&self.gpu);
        }
    }
}

fn sun(degrees: f32, from: f32, power: f32) -> Lamp {
    let (up, around) = (degrees.to_radians(), from.to_radians());
    Lamp {
        kind: LampKind::Sun,
        at: Vec3::ZERO,
        ahead: -Vec3::new(up.cos() * around.cos(), up.cos() * around.sin(), up.sin()),
        power: Vec3::new(1.0, 0.93, 0.82) * power,
        radius: 0.0047,
        reach: 1e5,
        shadow: true,
        people_only: false,
        mirrored: 1.0,
        housing: 0.0,
    }
}

/// Somebody of 70 kilograms stands on one foot for a moment: all of the sole, and then a little more on the heel.
fn shoe(at: Vec2, yaw: f32, from: f32) -> [Contact; 2] {
    let ahead = Vec2::from_angle(yaw + std::f32::consts::FRAC_PI_2);
    let part = |along: f32, half: Vec2, share: f32, from: f32| Contact {
        from,
        seconds: 0.3,
        at: (at + ahead * along).extend(0.0),
        normal: Vec3::Z,
        impulse: Vec3::NEG_Z * 700.0 * 0.3 * share,
        print: Print { half, yaw, oval: true },
        slip: Vec3::ZERO,
        comes: None,
        source: 1,
    };
    [part(0.0, Vec2::new(0.047, 0.145), 0.75, from), part(-0.1, Vec2::new(0.037, 0.042), 0.25, from + 0.05)]
}

fn bed(name: &str, cell: f32, contacts: &[Contact]) -> Bed {
    let grounds = Grounds::open(&Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/grounds.json")).unwrap();
    Bed::new(grounds.find(name).unwrap(), cell).with(contacts)
}

fn lies(bed: &mut Bed, second: f32, on: u64) -> Vec<Soft> {
    vec![Soft::new(1, Arc::new(bed.at(second).clone()), vec![on])]
}

/// The pixel in which a place of the world is.
fn pixel(camera: &Camera, size: [u32; 2], at: Vec3) -> Vec2 {
    let there = camera.turn.inverse() * (at - camera.eye);
    let wide = (camera.width / 2.0).tan();
    let side = Vec2::new(there.x, -there.z) / there.y / wide;
    Vec2::new((side.x + 1.0) * 0.5 * size[0] as f32, (side.y * size[0] as f32 / size[1] as f32 + 1.0) * 0.5 * size[1] as f32)
}

fn bright(light: Vec3) -> f32 {
    light.dot(Vec3::new(0.2126, 0.7152, 0.0722))
}

/// The mean light of the pixels around some places.
fn there(light: &[Vec3], camera: &Camera, size: [u32; 2], places: impl IntoIterator<Item = Vec3>) -> f32 {
    let (mut sum, mut many) = (0.0, 0);
    for at in places {
        let at = pixel(camera, size, at);
        assert!(at.cmpge(Vec2::ONE).all() && at.x < size[0] as f32 - 1.0 && at.y < size[1] as f32 - 1.0, "{at} is not in the picture");
        sum += bright(light[at.y as usize * size[0] as usize + at.x as usize]);
        many += 1;
    }
    sum / many as f32
}

/// The looks that go with the shared grounds.
fn covered_with(name: &str) -> pack::Material {
    match name {
        "powder_snow" => paint("snow", &[]),
        "dry_sand" => paint("earth", &[]),
        "wet_sand" => paint("earth", &[("wet", &[0.85]), ("uneven", &[0.06])]),
        "mud" => paint("earth", &[("wet", &[0.9]), ("color", &[0.27, 0.185, 0.115]), ("clods", &[0.8]), ("uneven", &[0.2]), ("mixed", &[0.15])]),
        "soil" => paint(
            "earth",
            &[("color", &[0.17, 0.108, 0.066]), ("wet", &[0.25]), ("grain", &[0.001]), ("clods", &[0.7]), ("uneven", &[0.25]), ("mixed", &[0.4])],
        ),
        _ => matte(),
    }
}

/// Somebody who walks to and fro in front of the eye, 200 steps on five metres by five.
fn walked(count: usize) -> Vec<Contact> {
    let step = |it: usize| {
        let (row, along) = (it / 20, it % 20);
        shoe(Vec2::new(row as f32 * 0.5 - 2.25 + 0.1 * (along % 2) as f32, along as f32 * 0.25 - 2.4), 0.2 * (it as f32 * 1.7).sin(), it as f32 * 0.01)
    };
    (0..count).flat_map(step).collect()
}

const SIZE: [u32; 2] = [640, 360];

fn scene(eye: Vec3, to: Vec3, things: &[&Thing], soft: &[Soft]) -> Frame {
    Frame {
        camera: Camera::looking(eye, to, 0.7),
        lamps: vec![sun(10.0, 20.0, 9.0)],
        things: things.iter().map(|it| (*it).clone()).collect(),
        sky: Vec3::new(0.3, 0.4, 0.6),
        cut: true,
        soft: soft.to_vec(),
        ..Default::default()
    }
}

/// A small round print in the middle of one tile, so that nothing happened near the sides of that.
fn stamp(from: f32) -> Contact {
    let mut it = shoe(Vec2::ZERO, 0.0, from)[1];
    it.at = Vec3::new(0.128, 0.128, 0.0);
    it.print.half = Vec2::splat(0.025);
    it.impulse = Vec3::NEG_Z * 12.0;
    it
}

const LANDS: [(&str, Land); 3] = [
    ("flat", Land { half: 6.0, many: 12, high: flat }),
    ("sloping", Land { half: 6.0, many: 12, high: hill }),
    ("rolling", Land { half: 6.0, many: 240, high: rolling }),
];

#[test]
fn a_bed_that_nothing_touched_changes_no_picture() {
    if std::env::var_os("HEAVEN_NO_CARD").is_some() {
        return;
    }
    let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    for (blocks, many) in [(false, 12), (true, 240), (false, 1000)] {
        // Something will press on it, but not yet.
        let mut bed = bed("powder_snow", 0.004, &[stamp(5.0)]);
        // Each in a renderer of its own, because the noise goes on with every picture.
        let take = |soft: &[Soft]| {
            let mut room = Room { gpu: Gpu::new(None).unwrap(), renderer: None, size: SIZE, _turn: None };
            room.open(Settle::Patience(4));
            let floor = room.land(Land { half: 2.0, many, high: gentle }, blocks, covered_with("powder_snow"), 1);
            room.draw(&scene(Vec3::new(0.3, -0.6, 0.4), Vec3::ZERO, &[&floor], soft))
        };
        let without = take(&[]);
        assert!(take(&lies(&mut bed, 1.0, 1)) == without, "blocks {blocks}, {many} squares");
        assert!(take(&lies(&mut bed, 6.0, 1)) != without, "nobody sees the print, blocks {blocks}, {many} squares");
    }
}

/// Light from the side finds every edge. It is held against the same place without a patch, and against a line on untouched ground beside it.
#[test]
fn nobody_can_see_where_a_patch_ends() {
    let Some(mut room) = Room::new(Settle::Patience(256), SIZE) else { return };
    for (name, land) in LANDS {
        for blocks in [false, true] {
            let floor = room.land(land, blocks, matte(), 1);
            let mut bed = bed("dry_sand", 0.004, &[stamp(0.0)]);
            let soft = lies(&mut bed, 2.0, 1);
            assert_eq!(soft[0].dents.tiles.len(), 1);
            let on = |x: f32, y: f32| Vec3::new(x, y, (land.high)(Vec2::new(x, y)));
            for (view, eye) in [("close", Vec3::new(0.2, -0.5, 0.45)), ("grazing", Vec3::new(0.35, -0.55, 0.09))] {
                // Light straight from the lamp has hardly any noise, so there it may be strict. Then all of the light.
                for (straight, least) in [(true, 0.0015), (false, 0.008)] {
                    room.renderer.as_mut().unwrap().straight = straight;
                    let mut frame = scene(on(eye.x, eye.y) + Vec3::Z * eye.z, on(0.128, 0.0), &[&floor], &soft);
                    let new = room.draw(&frame);
                    assert_eq!(room.renderer.as_ref().unwrap().pressed().tiles, 1);
                    frame.soft.clear();
                    let old = room.draw(&frame);
                    let line = |light: &[Vec3], y: f32| {
                        there(light, &frame.camera, SIZE, (0..240).map(|it| on(0.02 + (it / 4) as f32 * 0.0036, y + (it % 4) as f32 * 0.002 - 0.003)))
                    };
                    // Across the front side of the tile, which is at 0, and the same three centimetres before that.
                    let step = |light: &[Vec3], y: f32| (line(light, y + 0.007) - line(light, y - 0.007)).abs() / line(light, y);
                    let (border, beside, before) = (step(&new, 0.0), step(&new, -0.03), step(&old, 0.0));
                    let moved = (line(&new, 0.007) / line(&old, 0.007) - 1.0).abs();
                    assert!(border < beside.max(before) + least, "{name}, blocks {blocks}, {view}: {border} over the border and {beside} beside it");
                    assert!(moved < least, "{name}, blocks {blocks}, {view}: inside it is {moved} lighter or darker than without a patch");
                }
            }
        }
    }
}

/// Black ground under a glaring sky: any gap between two patches, or between a patch and the ground, would shine.
#[test]
fn no_light_comes_through_between_patches() {
    let Some(mut room) = Room::new(Settle::Patience(24), SIZE) else { return };
    let black = || paint("plain", &[("color", &[0.0; 3]), ("rough", &[1.0]), ("specular", &[0.0])]);
    for (name, land) in LANDS {
        for blocks in [false, true] {
            let floor = room.land(land, blocks, black(), 1);
            let mut bed = bed("powder_snow", 0.01, &walked(60));
            let soft = lies(&mut bed, 100.0, 1);
            let on = |x: f32, y: f32, up: f32| Vec3::new(x, y, (land.high)(Vec2::new(x, y)) + up);
            for (eye, to) in [(on(-1.5, -2.6, 0.5), on(-1.5, -1.2, 0.0)), (on(-1.5, -3.6, 1.7), on(-1.5, 0.0, 0.0)), (on(-1.8, -1.0, 0.7), on(-1.6, -0.6, 0.0))]
            {
                let mut frame = scene(eye, to, &[&floor], &soft);
                frame.lamps.clear();
                frame.sky = Vec3::splat(1000.0);
                let light = room.draw(&frame);
                let told = room.renderer.as_ref().unwrap().pressed();
                // Wherever the ground hid the sky before anybody walked on it, it still does.
                frame.soft.clear();
                let bare = room.draw(&frame);
                let hidden = bare.iter().filter(|it| bright(**it) == 0.0).count();
                assert!(hidden * 2 > bare.len(), "{hidden} pixels of ground say little");
                // Not at the horizon, where a pixel sees a little of both.
                let wide = SIZE[0] as usize;
                let inside = |at: usize| {
                    let (x, y) = (at % wide, at / wide);
                    let around = |y: usize| (x.max(1) - 1..(x + 2).min(wide)).all(|x| bright(bare[y * wide + x]) == 0.0);
                    (y.max(1) - 1..(y + 2).min(SIZE[1] as usize)).all(around)
                };
                let most = (0..light.len()).filter(|it| inside(*it)).map(|it| bright(light[it])).fold(0.0, f32::max);
                assert!(told.tiles > 20 && most < 0.5, "{name}, blocks {blocks}: {most} shines through");
            }
        }
    }
}

#[test]
fn a_low_lamp_leaves_the_bottom_of_a_print_dark_and_a_mirror_shows_it() {
    let Some(mut room) = Room::new(Settle::Patience(64), SIZE) else { return };
    for (blocks, many) in [(false, 12), (true, 240), (false, 1000)] {
        let floor = room.land(Land { half: 2.0, many, high: flat }, blocks, matte(), 1);
        let mut bed = bed("powder_snow", 0.004, &shoe(Vec2::ZERO, 0.0, 0.0));
        let soft = lies(&mut bed, 2.0, 1);
        let deep = -bed.high(Vec2::ZERO);
        assert!(deep > 0.08, "{deep}");
        let mut frame = scene(Vec3::new(0.0, -0.35, 0.9), Vec3::ZERO, &[&floor], &soft);
        frame.sky = Vec3::ZERO;
        room.renderer.as_mut().unwrap().straight = true;
        let light = room.draw(&frame);
        let camera = frame.camera;
        let bottom = there(&light, &camera, SIZE, (-4..5).map(|it| Vec3::new(0.0, it as f32 * 0.01, -deep)));
        let beside = there(&light, &camera, SIZE, (-4..5).map(|it| Vec3::new(0.25, it as f32 * 0.01, 0.0)));
        assert!(bottom < 0.02 * beside, "{bottom} at the bottom and {beside} beside it");
        // The bank on the other side of the lamp throws a shadow on the ground around.
        frame.soft.clear();
        let bare = there(&room.draw(&frame), &camera, SIZE, (-4..5).map(|it| Vec3::new(0.0, it as f32 * 0.01, 0.0)));
        assert!((bare / beside - 1.0).abs() < 0.03, "{bare} without a print and {beside}");
        room.renderer.as_mut().unwrap().straight = false;

        // Somebody looks into an upright mirror behind it, and sees the ground only in there.
        let glass = room.mirror(2);
        let mut frame = scene(Vec3::new(0.0, -0.9, 0.55), Vec3::new(0.0, 1.0, 0.0), &[&floor, &glass], &soft);
        frame.camera.width = 0.25;
        let with = room.draw(&frame);
        frame.soft.clear();
        let without = room.draw(&frame);
        // The place in the glass where one sees the middle of the print: as far behind it as the print is before it.
        let places = || (-2..3).map(|it| Vec3::new(it as f32 * 0.01, 1.0, 0.0));
        let (dark, light) = (there(&with, &frame.camera, SIZE, places()), there(&without, &frame.camera, SIZE, places()));
        assert!(dark < 0.6 * light, "the mirror shows {dark} where the print is and {light} without one");
    }
}

#[test]
fn going_back_in_time_gives_the_same_picture_again() {
    if std::env::var_os("HEAVEN_NO_CARD").is_some() {
        return;
    }
    let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    for blocks in [false, true] {
        let after = |seconds: [f32; 3]| {
            let mut room = Room { gpu: Gpu::new(None).unwrap(), renderer: None, size: SIZE, _turn: None };
            room.open(Settle::Patience(4));
            let floor = room.land(Land { half: 6.0, many: 240, high: rolling }, blocks, covered_with("powder_snow"), 1);
            let mut bed = bed("powder_snow", 0.004, &walked(60));
            let up = rolling(Vec2::new(-1.8, -1.5));
            let mut last = Vec::new();
            for second in seconds {
                last = room.draw(&scene(Vec3::new(-1.8, -2.4, 0.8 + up), Vec3::new(-1.8, -1.5, up), &[&floor], &lies(&mut bed, second, 1)));
            }
            last
        };
        let straight = after([0.4, 0.4, 0.4]);
        assert!(after([0.1, 3.0, 0.4]) == straight, "blocks {blocks}");
        assert!(after([0.4, 0.4, 0.1]) != straight, "blocks {blocks}");
    }
}

#[test]
fn only_what_changed_goes_to_the_card() {
    let Some(mut room) = Room::new(Settle::Patience(1), SIZE) else { return };
    let floor = room.land(LANDS[2].1, true, matte(), 1);
    let mut bed = bed("dry_sand", 0.004, &walked(40));
    let mut draw = |soft: Vec<Soft>, cut: bool| {
        room.draw(&Frame { cut, ..scene(Vec3::new(-2.0, -3.0, 1.6), Vec3::new(-2.0, -1.0, 0.0), &[&floor], &soft) });
        room.renderer.as_ref().unwrap().pressed()
    };
    draw(lies(&mut bed, 100.0, 1), true);
    // The same squares in another list are still the same.
    let still = draw(lies(&mut bed, 101.0, 1), false);
    assert_eq!((still.sent, still.laid, still.pressed), (0, 0, 0));
    assert!(still.tiles > 40, "{still:?}");
    // It may lie on the corner of four tiles, and those have twelve others around them.
    bed.press(Contact { from: 102.0, at: Vec3::new(-1.9, -1.4, 0.0), ..stamp(0.0) });
    let one = draw(lies(&mut bed, 103.0, 1), false);
    assert!((1..=16).contains(&one.sent) && one.pressed <= 16 && one.laid <= one.pressed, "{one:?}");
    let after = draw(lies(&mut bed, 104.0, 1), false);
    assert_eq!((after.sent, after.pressed), (0, 0));
    // Ground that never had a print comes in finer first, and then its patch lies on that. It ends all the same.
    bed.press(Contact { from: 110.0, ..stamp(0.0) });
    let far: Vec<_> = (0..12).map(|_| draw(lies(&mut bed, 111.0, 1), false)).collect();
    assert!(far[0].sent == 1 && far.iter().map(|it| it.laid).sum::<u64>() <= 4 && far[11].pressed == 0, "{far:?}");
}

/// Patches that lie still take less memory, and nobody may see that, nor when somebody steps on them afterwards.
#[test]
fn what_lies_still_gets_small_and_stays_the_same() {
    if std::env::var_os("HEAVEN_NO_CARD").is_some() {
        return;
    }
    let _turn = TURN.lock().unwrap_or_else(PoisonError::into_inner);
    let step = Contact { from: 100.0, at: Vec3::new(-1.9, -1.4, 0.0), ..stamp(0.0) };
    let mut bed = bed("dry_sand", 0.004, &walked(40).into_iter().chain([step]).collect::<Vec<_>>());
    let [still, pressed] = [50.0, 101.0].map(|second| lies(&mut bed, second, 1));
    // The same number of pictures in both, because the noise goes on with every one.
    let run = |list: &[&Vec<Soft>]| {
        let mut room = Room { gpu: Gpu::new(None).unwrap(), renderer: None, size: SIZE, _turn: None };
        room.open(Settle::Patience(1));
        let floor = room.land(LANDS[2].1, true, matte(), 1);
        let all = list.iter().map(|soft| {
            let light = room.draw(&scene(Vec3::new(-2.0, -3.0, 1.6), Vec3::new(-2.0, -1.0, 0.0), &[&floor], soft));
            (light, room.renderer.as_ref().unwrap().pressed().bytes)
        });
        all.collect::<Vec<_>>()
    };
    const PICTURES: usize = 60;
    let calm = run(&[&still; PICTURES]);
    assert!(calm[PICTURES - 1].1 < calm[0].1 * 3 / 4);
    // Nothing of it was there before the last picture, so there all of it is new and large.
    let mut late = vec![&NOTHING as &Vec<Soft>; PICTURES - 1];
    late.push(&still);
    assert!(run(&late)[PICTURES - 1].0 == calm[PICTURES - 1].0, "it looks different once it is small");
    let mut stepped = vec![&still; PICTURES - 1];
    stepped.push(&pressed);
    late[PICTURES - 1] = &pressed;
    assert!(run(&stepped)[PICTURES - 1].0 == run(&late)[PICTURES - 1].0, "a step on what was small looks different");
}

static NOTHING: Vec<Soft> = Vec::new();

#[test]
fn what_is_pressed_moves_in_the_picture_and_the_ground_around_it_does_not() {
    let Some(mut room) = Room::new(Settle::Network(Quality::Whole), SIZE) else { return };
    for (blocks, many) in [(false, 12), (true, 240), (false, 1000)] {
        let floor = room.land(Land { half: 2.0, many, high: flat }, blocks, matte(), 1);
        let mut bed = bed("powder_snow", 0.004, &shoe(Vec2::ZERO, 0.0, 0.0));
        let mut frame = scene(Vec3::new(0.0, -0.8, 0.8), Vec3::ZERO, &[&floor], &[]);
        let mut motion = |second: f32, cut: bool| {
            (frame.soft, frame.cut, frame.seconds) = (lies(&mut bed, second, 1), cut, second);
            room.draw(&frame);
            let (motion, size) = room.renderer.as_ref().unwrap().read_motion(&mut room.gpu).unwrap();
            let read = |at: Vec3| {
                let at = pixel(&frame.camera, size, at);
                Vec2::from(motion[at.y as usize * size[0] as usize + at.x as usize])
            };
            let high = bed.high(Vec2::ZERO);
            (read(Vec3::new(0.0, 0.0, high)), read(Vec3::new(0.4, 0.1, 0.0)), high)
        };
        let (_, _, before) = motion(0.10, true);
        let (inside, around, now) = motion(0.10 + 1.0 / 60.0, false);
        let [was, is] = [before, now].map(|high| pixel(&Camera::looking(Vec3::new(0.0, -0.8, 0.8), Vec3::ZERO, 0.7), SIZE, Vec3::Z * high));
        assert!((inside - (was - is)).length() < 0.35, "{inside} is not {}", was - is);
        assert!((was - is).length() > 1.0 && around.length() < 0.02, "{around}");
        motion(1.0, false);
        let (inside, around, _) = motion(1.0 + 1.0 / 60.0, false);
        assert!(inside.length() < 0.02 && around.length() < 0.02, "{inside} and {around} after it came to rest");
    }
}

/// How much two pictures differ, as a share of the first one.
fn differ(a: &[Vec3], b: &[Vec3]) -> f32 {
    a.iter().zip(b).map(|(a, b)| bright((*a - *b).abs())).sum::<f32>() / a.iter().map(|it| bright(*it)).sum::<f32>()
}

/// Rays tell only eight beds apart by themselves. A plate that is the ninth one hangs over the first one, and a patch may not land on it.
#[test]
fn more_than_eight_beds_each_lie_on_their_own_ground() {
    let Some(mut room) = Room::new(Settle::Patience(32), SIZE) else { return };
    // Light straight from the lamp has hardly any noise.
    room.renderer.as_mut().unwrap().straight = true;
    let slope = room.land(LANDS[1].1, false, matte(), 1);
    // It throws no shadow, or nobody would see what is wrong below it.
    let plate = Thing { shadow: false, ..room.land(Land { half: 0.3, many: 1, high: |_| 0.3 }, false, matte(), 2) };
    let print = bed("powder_snow", 0.004, &[stamp(0.0)]).at(2.0).clone();
    let soft = |id: u64, on: u64| Soft::new(id, Arc::new(print.clone()), vec![on]);
    let nothing = |id: u64| Soft::new(id, Arc::new(Bed::at(&mut bed("mud", 0.01, &[]), 0.0).clone()), vec![77]);
    let few = vec![soft(3, 1), soft(4, 2)];
    let many: Vec<_> = [soft(1, 1)].into_iter().chain((10..17).map(nothing)).chain([soft(2, 2)]).collect();
    assert_eq!(many.len(), 9);
    let mut take = |soft: &[Soft]| room.draw(&scene(Vec3::new(0.5, -1.0, 0.25), Vec3::new(0.1, 0.1, 0.1), &[&slope, &plate], soft));
    // Under other numbers, because a patch that lies stays as it is.
    let (many, few) = (take(&many), take(&few));
    assert!(differ(&few, &many) < 0.003, "{}", differ(&few, &many));
}

/// A roof in the same shape, over the height that gives way.
#[test]
fn a_roof_over_fine_ground_stays_as_it_is() {
    let Some(mut room) = Room::new(Settle::Patience(32), SIZE) else { return };
    // Light straight from the lamp has hardly any noise.
    room.renderer.as_mut().unwrap().straight = true;
    let house = room.stand(&sheets(Land { half: 0.5, many: 200, high: flat }, &[(0.0, true), (0.3, true)]), covered_with("powder_snow"), 1);
    let mut soft = lies(&mut bed("powder_snow", 0.004, &shoe(Vec2::ZERO, 0.0, 0.0)), 2.0, 1);
    soft[0].below = 0.15;
    let mut frame = scene(Vec3::new(0.0, -0.3, 0.9), Vec3::Z * 0.3, &[&house], &soft);
    let with = room.draw(&frame);
    frame.soft.clear();
    let (without, again) = (room.draw(&frame), room.draw(&frame));
    assert!(differ(&without, &with) < 1.5 * differ(&without, &again), "{}", differ(&without, &with));
}

/// The underside of a cushion neither moves nor looks as if somebody stood on it.
#[test]
fn the_underside_of_a_cushion_is_not_trodden() {
    let Some(mut room) = Room::new(Settle::Patience(32), SIZE) else { return };
    // Light straight from the lamp has hardly any noise.
    room.renderer.as_mut().unwrap().straight = true;
    let cushion = room.stand(&sheets(Land { half: 0.5, many: 200, high: flat }, &[(0.0, true), (-0.2, false)]), covered_with("powder_snow"), 1);
    let soft = lies(&mut bed("powder_snow", 0.004, &shoe(Vec2::ZERO, 0.0, 0.0)), 2.0, 1);
    let mut frame = scene(Vec3::new(0.0, -0.3, -0.8), Vec3::Z * -0.2, &[&cushion], &soft);
    frame.lamps[0].ahead = Vec3::new(0.3, 0.2, 1.0).normalize();
    let with = room.draw(&frame);
    frame.soft.clear();
    let without = room.draw(&frame);
    assert!(differ(&without, &with) < 0.01, "{}", differ(&without, &with));
}

/// It is the size in the world that counts, whatever units a shape was made in.
#[test]
fn how_large_a_shape_stands_decides_who_needs_a_patch() {
    let Some(mut room) = Room::new(Settle::Patience(1), SIZE) else { return };
    let soft = lies(&mut bed("powder_snow", 0.004, &shoe(Vec2::ZERO, 0.0, 0.0)), 2.0, 1);
    for (half, many, scale, patched) in [(0.1, 100, 10.0, true), (100.0, 400, 0.01, false), (1.0, 400, 1.0, false)] {
        let place = Affine3A::from_scale(Vec3::splat(scale));
        let floor = Thing { place, ..room.land(Land { half, many, high: flat }, false, matte(), 1) };
        room.draw(&scene(Vec3::new(0.0, -0.5, 0.5), Vec3::ZERO, &[&floor], &soft));
        let tiles = room.renderer.as_ref().unwrap().pressed().tiles;
        assert_eq!(tiles > 0, patched, "{half} metres, {scale} times as large: {tiles} tiles");
    }
}

#[test]
fn a_tangent_that_says_nothing_does_no_harm() {
    let Some(mut room) = Room::new(Settle::Patience(32), SIZE) else { return };
    // Light straight from the lamp has hardly any noise.
    room.renderer.as_mut().unwrap().straight = true;
    let soft = lies(&mut bed("powder_snow", 0.004, &shoe(Vec2::ZERO, 0.3, 0.0)), 2.0, 1);
    for many in [8, 250] {
        let good = ground(Land { half: 0.5, many, high: flat }, false);
        // Along the normal, as a file from elsewhere may have it.
        let mut out = Writer::default();
        for (name, it) in good.names().filter(|(name, _)| *name != "frames") {
            out.copy(name, &it.kind, good.bytes(name).unwrap());
        }
        let up = pack::frame(Vec3::Z, Vec4::X)[0];
        out.put("frames", "u32x2", &vec![[up, up & !1]; good.get::<[u32; 2]>("frames").unwrap().len()]);
        let odd = out.memory("mesh", &good.header::<pack::Mesh>().unwrap()).unwrap();
        let pictures = [&good, &odd, &good].map(|it| {
            let floor = room.stand(it, matte(), 1);
            room.draw(&scene(Vec3::new(0.1, -0.5, 0.5), Vec3::ZERO, &[&floor], &soft))
        });
        assert!(pictures[1].iter().all(|it| it.is_finite()));
        let (odd, noise) = (differ(&pictures[0], &pictures[1]), differ(&pictures[0], &pictures[2]));
        assert!(odd < noise * 1.5);
    }
}

#[test]
fn ground_that_nobody_touched_needs_no_points_of_its_own() {
    let Some(mut room) = Room::new(Settle::Patience(1), SIZE) else { return };
    let floor = room.land(Land { half: 0.5, many: 200, high: flat }, false, matte(), 1);
    let mut bed = bed("powder_snow", 0.004, &[stamp(5.0)]);
    let mut bodies = |second: f32| {
        room.draw(&scene(Vec3::new(0.0, -0.5, 0.5), Vec3::ZERO, &[&floor], &lies(&mut bed, second, 1)));
        room.renderer.as_ref().unwrap().memory_state().4
    };
    assert_eq!(bodies(1.0), 0);
    assert_eq!(bodies(6.0), 1);
}

/// A shape with fine triangles goes down itself. That has to look as a patch does.
#[test]
fn a_fine_shape_and_a_patch_give_the_same_print() {
    let Some(mut room) = Room::new(Settle::Patience(64), SIZE) else { return };
    // Light straight from the lamp has hardly any noise.
    room.renderer.as_mut().unwrap().straight = true;
    for (name, paint) in [("dry_sand", matte()), ("powder_snow", covered_with("powder_snow")), ("mud", covered_with("mud"))] {
        let mut bed = bed(name, 0.004, &shoe(Vec2::ZERO, 0.3, 0.0));
        let soft = lies(&mut bed, 2.0, 1);
        let [patch, fine] = [8, 500].map(|many| {
            let floor = room.land(Land { half: 1.0, many, high: flat }, false, paint.clone(), 1);
            let light = room.draw(&scene(Vec3::new(0.1, -0.5, 0.5), Vec3::ZERO, &[&floor], &soft));
            assert_eq!(room.renderer.as_ref().unwrap().pressed().tiles == 0, many == 500);
            light
        });
        // The walls by themselves, where the ground broke and crumbs lie in its looks.
        let slope = |at: Vec2| {
            Vec2::new(bed.high(at + Vec2::X * 0.004) - bed.high(at - Vec2::X * 0.004), bed.high(at + Vec2::Y * 0.004) - bed.high(at - Vec2::Y * 0.004)) / 0.008
        };
        let camera = Camera::looking(Vec3::new(0.1, -0.5, 0.5), Vec3::ZERO, 0.7);
        let walls: Vec<usize> = (0..10_000)
            .map(|it| Vec2::new((it % 100) as f32 - 50.0, (it / 100) as f32 - 50.0) * 0.004)
            .filter(|at| slope(*at).length() > 1.2)
            .map(|at| pixel(&camera, SIZE, at.extend(bed.high(at))))
            .filter(|at| at.cmpge(Vec2::ZERO).all() && at.x < SIZE[0] as f32 && at.y < SIZE[1] as f32)
            .map(|at| at.y as usize * SIZE[0] as usize + at.x as usize)
            .collect();
        let [a, b] = [&patch, &fine].map(|light| walls.iter().map(|it| light[*it]).collect::<Vec<_>>());
        assert!(differ(&patch, &fine) < 0.05, "{name}: {}", differ(&patch, &fine));
        assert!(walls.is_empty() || differ(&a, &b) < 0.075, "{name}: {} on the walls", differ(&a, &b));
    }
}

/// A cushion on a seat stands and turns with that. With the eye and the lamp turned along, nothing of it may look different.
#[test]
fn a_bed_may_stand_somewhere_else_and_turned() {
    let Some(mut room) = Room::new(Settle::Patience(64), SIZE) else { return };
    let mut bed = bed("powder_snow", 0.004, &shoe(Vec2::ZERO, 0.3, 0.0));
    let turn = Affine3A::from_rotation_translation(Quat::from_rotation_z(0.9) * Quat::from_rotation_x(0.35), Vec3::new(3.0, -2.0, 1.2));
    for many in [8, 250] {
        let floor = room.land(Land { half: 0.5, many, high: flat }, false, matte(), 1);
        let mut frame = scene(Vec3::new(0.1, -0.5, 0.5), Vec3::ZERO, &[&floor], &lies(&mut bed, 2.0, 1));
        let here = room.draw(&frame);
        for it in &mut frame.things {
            it.place = turn;
        }
        frame.soft[0].place = turn;
        frame.camera.eye = turn.transform_point3(frame.camera.eye);
        frame.camera.turn = Quat::from_affine3a(&turn) * frame.camera.turn;
        frame.lamps[0].ahead = turn.transform_vector3(frame.lamps[0].ahead);
        let there = room.draw(&frame);
        let sum: f32 = here.iter().map(|it| bright(*it)).sum();
        let off: f32 = here.iter().zip(&there).map(|(a, b)| bright((*a - *b).abs())).sum();
        assert!(off < 0.03 * sum, "{many}: {}", off / sum);
    }
}

#[test]
fn clods_lie_on_the_ground_with_a_shadow_and_dust_hangs_over_it() {
    let Some(mut room) = Room::new(Settle::Patience(32), SIZE) else { return };
    let floor = room.land(LANDS[0].1, false, matte(), 1);
    let renderer = room.renderer.as_mut().unwrap();
    let dark = renderer.material(paint("plain", &[("color", &[0.02; 3]), ("rough", &[1.0]), ("specular", &[0.0])]));
    let crumb = renderer.shape(&mut room.gpu, "clod", &clod().unwrap(), vec![dark]).unwrap();
    let mut frame = scene(Vec3::new(0.0, -0.7, 0.7), Vec3::ZERO, &[&floor], &[]);
    let bare = room.draw(&frame);
    // Two rows of them, so that whoever draws many at once has to put each in its own place.
    let places: Vec<Vec3> = (0..40).map(|it| Vec3::new((it % 8) as f32 * 0.05 - 0.175, (it / 8) as f32 * 0.05 - 0.1, 0.006)).collect();
    let grains: Vec<Grain> = places.iter().enumerate().map(|(id, at)| Grain { id: id as u64 * 8, at: *at, turn: Quat::IDENTITY, size: 0.012 }).collect();
    scatter(&mut frame, &grains, crumb, SIZE[1]);
    assert_eq!(frame.things.len(), 41);
    let with = room.draw(&frame);
    for at in &places {
        let on = |light: &[Vec3], at: Vec3| there(light, &frame.camera, SIZE, [at]);
        assert!(on(&with, *at) < 0.3 * on(&bare, *at), "no clod at {at}");
        let shade = *at - Vec3::new(20f32.to_radians().cos(), 20f32.to_radians().sin(), 0.0) * 0.018 - Vec3::Z * 0.006;
        assert!(on(&with, shade) < 0.8 * on(&bare, shade), "no shadow of the clod at {at}");
    }
    let puff = |id: u64, x: f32| Puff { id, at: Vec3::new(x, 0.0, 0.04), radius: 0.06, thick: 40.0, gone: 0.1, age: 0.2 };
    frame.things.truncate(1);
    dust(&mut frame, &[puff(1024, -0.1), puff(1032, 0.0), puff(1040, 0.1)], Vec3::splat(0.05));
    let hazy = there(&room.draw(&frame), &frame.camera, SIZE, [Vec3::new(0.0, 0.0, 0.04)]);
    let clear = there(&bare, &frame.camera, SIZE, [Vec3::new(0.0, 0.0, 0.04)]);
    assert!((hazy / clear - 1.0).abs() > 0.1, "{hazy} through dust and {clear} without");
}
