//! Pictures on a card that is full. On a machine without a graphics card set HEAVEN_NO_CARD=1.

use std::{collections::BTreeMap, path::Path};

use glam::{Affine3A, Vec2, Vec3, Vec4};
use heaven_asset::{
    blob::{Blobs, Writer},
    pack::{self, Guides, HairFeel, Strand, StrandGroup, StrandPoint},
};
use heaven_gpu::Gpu;
use heaven_render::{Camera, Frame, Hair, HairLook, Lamp, LampKind, MaterialId, Packer, Renderer, Settle, Thing};

fn open() -> Option<(Gpu, Renderer)> {
    if std::env::var_os("HEAVEN_NO_CARD").is_some() {
        return None;
    }
    let mut gpu = Gpu::new(None).unwrap();
    let renderer = Renderer::new(&mut gpu, &Path::new(env!("CARGO_MANIFEST_DIR")).join("../../shaders"), [256, 144], Settle::Patience(1)).unwrap();
    Some((gpu, renderer))
}

fn view(far: f32) -> Frame {
    Frame {
        camera: Camera::looking(Vec3::NEG_Y * far, Vec3::ZERO, 0.5),
        lamps: vec![Lamp {
            kind: LampKind::Sphere,
            at: Vec3::new(1.0, -4.0, 2.0),
            ahead: Vec3::NEG_Z,
            power: Vec3::splat(40.0),
            radius: 0.05,
            reach: 100.0,
            shadow: true,
            people_only: false,
            mirrored: 1.0,
            housing: 0.0,
        }],
        ..Default::default()
    }
}

/// How often the card refused something in so many pictures. Threads ask, so each picture gives them a moment.
fn refusals(gpu: &mut Gpu, renderer: &mut Renderer, frame: &Frame, pictures: u32) -> u32 {
    let before = gpu.refused();
    for _ in 0..pictures {
        renderer.draw(gpu, frame).expect("a full card shows less, and never nothing");
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    gpu.refused() - before
}

fn saved(name: &str, save: impl FnOnce(&Path)) -> Blobs {
    let path = std::env::temp_dir().join(format!("heaven-full-{}-{name}", std::process::id()));
    save(&path);
    let blobs = Blobs::open(&path).unwrap();
    std::fs::remove_file(path).unwrap();
    blobs
}

/// A flat board of two metres with one metre to a texture.
fn board(gpu: &mut Gpu, renderer: &mut Renderer, paint: MaterialId) -> Thing {
    let points = [[-1.0f32, 0.0, -1.0], [1.0, 0.0, -1.0], [1.0, 0.0, 1.0], [-1.0, 0.0, 1.0]];
    let blobs = saved("board", |path| {
        let mut out = Writer::default();
        out.put("points", "f32x3", &points)
            .put("frames", "u32x2", &[pack::frame(Vec3::NEG_Y, Vec4::new(1.0, 0.0, 0.0, 1.0)); 4])
            .put("uv", "f32x2", &points.map(|it| [it[0], it[2]]))
            .put("indices", "u32", &[0u32, 2, 1, 0, 3, 2]);
        let part = pack::MeshPart { slot: "all".into(), first: 0, count: 6, casts_shadow: true, ..Default::default() };
        out.save(path, "mesh", &pack::Mesh { stamp: String::new(), parts: vec![part], min: points[0], max: points[2], influences: 0, bones: vec![] }).unwrap();
    });
    Thing {
        id: 1,
        shape: renderer.shape(gpu, "board", &blobs, vec![paint]).unwrap(),
        place: Affine3A::IDENTITY,
        materials: vec![],
        bend: None,
        seen: true,
        shadow: true,
        person: false,
    }
}

/// A hilly wall of two metres, in blocks.
fn bake_wall(path: &Path) {
    const SIDE: u32 = 300;
    let row = SIDE + 1;
    let at = |x: u32, z: u32| {
        let (x, z) = (x as f32 / SIDE as f32 * 2.0 - 1.0, z as f32 / SIDE as f32 * 2.0 - 1.0);
        Vec3::new(x, 0.02 * (x * 90.0).sin() * (z * 70.0).cos(), z)
    };
    let points: Vec<Vec3> = (0..row).flat_map(|z| (0..row).map(move |x| at(x, z))).collect();
    let triangles = (0..SIDE)
        .flat_map(|z| (0..SIDE).map(move |x| z * row + x))
        .flat_map(|it| [([it, it + row + 1, it + 1], 0), ([it, it + row, it + row + 1], 0)])
        .collect::<Vec<_>>();
    let whole = heaven_bake::blocks::Whole {
        normals: vec![Vec3::NEG_Y; points.len()],
        tangents: vec![Vec4::new(1.0, 0.0, 0.0, 1.0); points.len()],
        uv: points.iter().map(|it| Vec2::new(it.x, it.z)).collect(),
        points,
        triangles,
    };
    let part = pack::MeshPart { slot: "all".into(), first: 0, count: whole.triangles.len() as u32 * 3, casts_shadow: true, ..Default::default() };
    heaven_bake::blocks::save(
        &heaven_bake::blocks::cut(&whole),
        path,
        pack::Blocks { stamp: String::new(), parts: vec![part], min: [-1.0, -0.1, -1.0], max: [1.0, 0.1, 1.0], blocks: vec![] },
    )
    .unwrap();
}

#[test]
fn a_texture_that_found_no_room_waits() {
    let Some((mut gpu, mut renderer)) = open() else { return };
    let texture = saved("texture", |path| {
        let about = pack::Texture { stamp: String::new(), width: 4096, height: 4096, mips: 13, format: pack::Texels::Bc7, srgb: true };
        let bytes: usize = (0..13).map(|mip| about.format.size(4096 >> mip, 4096 >> mip)).sum();
        let mut out = Writer::default();
        out.put("texels", "u8", &vec![0u8; bytes]);
        out.save(path, "texture", &about).unwrap();
    });
    renderer.texture(&mut gpu, "/Game/Wall", 4096, || Ok(texture)).unwrap();
    let paint =
        renderer.material(pack::Material { kind: "plain".into(), textures: BTreeMap::from([("color_map".into(), "/Game/Wall".into())]), ..Default::default() });
    let board = board(&mut gpu, &mut renderer, paint);
    let frame = |far: f32| Frame { things: vec![board.clone()], ..view(far) };
    refusals(&mut gpu, &mut renderer, &frame(1.4), 20);
    gpu.limit(0);
    let refused = refusals(&mut gpu, &mut renderer, &frame(0.2), 90);
    // Two threads may have asked before the first one was told.
    assert!((1..4).contains(&refused), "asked {refused} times in 90 pictures");
    renderer.close(&gpu);
}

#[test]
fn hair_that_found_no_room_waits() {
    let Some((mut gpu, mut renderer)) = open() else { return };
    let count = 40_000u32;
    let strands = (0..count)
        .map(|index| {
            let side = (index * 1597 % count) as f32 / count as f32;
            Strand {
                root: [side * 0.2 - 0.1, (index % 7) as f32 * 0.001, 0.05],
                span: 0.1,
                triangle: u32::MAX,
                guides: [0, 0, 0],
                shares: [255, 0, 0],
                seed: index as u16,
                first: 0,
                count: 3,
                ..Default::default()
            }
        })
        .collect();
    let hair = pack::Hair {
        feel: HairFeel { shape: 0.0, calm: 0.0, drag: 0.0, cling: 0.0, friction: 0.0, weight: 0.0 },
        groups: vec![StrandGroup { name: "all".into(), material: String::new(), first: 0, count, width: 0.0001 }],
        strands,
        points: [0.0f32, 0.5, 1.0].map(|along| StrandPoint { step: [0, 0, (-along * 32767.0) as i16], along: (along * 255.0) as u8, width: 255 }).to_vec(),
        guides: Guides { each: 4, points: (0..4).map(|step| [0.0, 0.0, 0.05 - step as f32 * 0.1 / 3.0]).collect(), ..Default::default() },
    };
    let material = renderer.material(pack::Material { kind: "strand".into(), ..Default::default() });
    let parcel = Packer::from_far(&gpu).hair("curtain", &hair).unwrap();
    let shape = renderer.take_hair(parcel);
    let look = HairLook { material, width: 0.0001, root: 1.0, tip: 1.0 };
    let frame = |far: f32| Frame {
        hair: vec![Hair { id: 1, shape, place: Affine3A::IDENTITY, looks: vec![look], guides: vec![], skin: None, head: 1, seen: true, shadow: true }],
        ..view(far)
    };
    refusals(&mut gpu, &mut renderer, &frame(1.0), 20);
    gpu.limit(0);
    let refused = refusals(&mut gpu, &mut renderer, &frame(0.3), 90);
    assert!((1..4).contains(&refused), "asked {refused} times in 90 pictures");
    renderer.close(&gpu);
}

/// The points of a block may find room and the structure that rays meet not any more. What stood there stays then.
#[test]
fn blocks_that_find_no_room_stay_as_they_are() {
    if std::env::var_os("HEAVEN_NO_CARD").is_some() {
        return;
    }
    let path = std::env::temp_dir().join(format!("heaven-full-{}-wall", std::process::id()));
    bake_wall(&path);
    for more in [0, 1, 3, 6] {
        let Some((mut gpu, mut renderer)) = open() else { return };
        let paint = renderer.material(pack::Material { kind: "plain".into(), ..Default::default() });
        let wall = Thing {
            id: 1,
            shape: renderer.blocks(Blobs::open(&path).unwrap(), vec![paint]).unwrap(),
            place: Affine3A::IDENTITY,
            materials: vec![],
            bend: None,
            seen: true,
            shadow: true,
            person: false,
        };
        let frame = |far: f32| Frame { things: vec![wall.clone()], ..view(far) };
        refusals(&mut gpu, &mut renderer, &frame(9.0), 10);
        gpu.limit(more << 20);
        refusals(&mut gpu, &mut renderer, &frame(8.0), 5);
        refusals(&mut gpu, &mut renderer, &frame(6.8), 5);
        refusals(&mut gpu, &mut renderer, &frame(0.5), 40);
        let light = renderer.read_light(&mut gpu).unwrap();
        assert!(light.iter().map(|it| it[0]).sum::<f32>() > 1.0, "the wall is there with {more} MB");
        renderer.close(&gpu);
    }
    std::fs::remove_file(path).unwrap();
}
