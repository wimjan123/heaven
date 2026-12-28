//! Hair in simple pictures. On a machine without a graphics card set HEAVEN_NO_CARD=1.

use std::{
    collections::BTreeMap,
    path::Path,
    sync::{Mutex, PoisonError},
};

use glam::{Affine3A, Quat, Vec3};
use heaven_asset::{
    blob::{Blobs, Writer},
    pack::{self, Guides, HairFeel, Strand, StrandGroup, StrandPoint},
};
use heaven_gpu::Gpu;
use heaven_render::{Camera, Frame, GuidePoint, Hair, HairLook, Lamp, LampKind, Quality, Renderer, Settle, Thing};

/// DLSS keeps one state for the whole program, so only one studio is open at a time.
static STUDIO: Mutex<Option<(Gpu, Renderer)>> = Mutex::new(None);

fn with_studio<R>(settle: Settle, f: impl FnOnce(&mut Gpu, &mut Renderer) -> R) -> Option<R> {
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
    let out = f(gpu, renderer);
    gpu.mistake().unwrap();
    Some(out)
}

const SIZE: [u32; 2] = [256, 144];

/// A curtain of strands that hang down from a bar, 20 cm wide and 10 cm long, on two guides with four points each.
fn curtain() -> pack::Hair {
    let count = 4000;
    let strands = (0..count)
        .map(|index| {
            // Shuffled, as the baker does it.
            let side = (index * 1597 % count) as f32 / count as f32;
            let share = (side * 255.0) as u8;
            Strand {
                root: [side * 0.2 - 0.1, (index % 7) as f32 * 0.001, 0.05],
                span: 0.1,
                triangle: u32::MAX,
                guides: [0, 1, 0],
                shares: [255 - share, share, 0],
                seed: index as u16,
                first: 0,
                count: 3,
                ..Default::default()
            }
        })
        .collect();
    let points = [0.0f32, 0.5, 1.0].map(|along| StrandPoint { step: [0, 0, (-along * 32767.0) as i16], along: (along * 255.0) as u8, width: 255 }).to_vec();
    let guides = [-0.1f32, 0.1].iter().flat_map(|side| (0..4).map(move |step| [*side, 0.0, 0.05 - step as f32 * 0.1 / 3.0])).collect();
    pack::Hair {
        feel: HairFeel { shape: 0.0, calm: 0.0, drag: 0.0, cling: 0.0, friction: 0.0, weight: 0.0 },
        groups: vec![StrandGroup { name: "all".into(), material: String::new(), first: 0, count: count as u32, width: 0.0001 }],
        strands,
        points,
        guides: Guides { each: 4, points: guides, ..Default::default() },
    }
}

/// Pictures of the curtain, one for each list of guides, as brightness from 0 to 1.
fn pictures(settle: Settle, place: Affine3A, melanin: f32, all: &[Vec<GuidePoint>]) -> Option<Vec<Vec<f32>>> {
    with_studio(settle, |gpu, renderer| {
        let material =
            renderer.material(pack::Material { kind: "strand".into(), values: BTreeMap::from([("melanin".into(), vec![melanin])]), ..Default::default() });
        let shape = renderer.hair(gpu, "curtain", &curtain()).unwrap();
        let at = place.transform_point3(Vec3::ZERO);
        let mut frame = Frame {
            camera: Camera::looking(at + Vec3::new(0.0, -0.6, 0.0), at, 0.5),
            lamps: vec![Lamp {
                kind: LampKind::Sphere,
                at: at + Vec3::new(0.3, -1.0, 0.5),
                ahead: Vec3::NEG_Z,
                power: Vec3::splat(4.0),
                radius: 0.05,
                reach: 100.0,
                shadow: true,
                people_only: false,
                mirrored: 1.0,
                housing: 0.0,
            }],
            ..Default::default()
        };
        all.iter()
            .map(|guides| {
                let look = HairLook { material, width: 0.0001, root: 1.0, tip: 1.0 };
                frame.hair = vec![Hair { id: 1, shape, place, looks: vec![look], guides: guides.clone(), skin: None, head: 1, seen: true, shadow: true }];
                frame.cut = true;
                renderer.draw(gpu, &frame).unwrap();
                frame.cut = false;
                if matches!(settle, Settle::Network(_)) {
                    (0..8).for_each(|_| drop(renderer.draw(gpu, &frame).unwrap()));
                }
                renderer.read_light(gpu).unwrap().iter().map(|it| (it[0] + it[1] + it[2]) / 3.0).collect()
            })
            .collect()
    })
}

/// The guides where a stiff head carries them, and then moved.
fn guides(place: Affine3A, moved: Vec3) -> Vec<GuidePoint> {
    let turn = Quat::from_mat3a(&place.matrix3);
    curtain()
        .guides
        .points
        .iter()
        .map(|at| GuidePoint { at: (place.transform_point3(Vec3::from(*at)) + moved).extend(0.0).into(), turn: turn.into() })
        .collect()
}

fn sum(picture: &[f32], columns: std::ops::Range<usize>) -> f32 {
    picture.chunks(SIZE[0] as usize).map(|row| row[columns.clone()].iter().sum::<f32>()).sum()
}

#[test]
fn guides_at_rest_look_like_stiff_hair_and_moved_ones_take_it_along() {
    let place = Affine3A::from_rotation_translation(Quat::from_rotation_z(0.3), Vec3::new(3.0, -2.0, 1.0));
    let Some(seen) = pictures(Settle::Patience(64), place, 0.3, &[vec![], guides(place, Vec3::ZERO), guides(place, Vec3::X * 0.12)]) else { return };
    let whole = sum(&seen[0], 0..256);
    assert!(whole > 10.0, "there is hair in the picture: {whole}");
    let apart: f32 = seen[0].iter().zip(&seen[1]).map(|(a, b)| (a - b).abs()).sum();
    assert!(apart < whole * 0.12, "{apart} of {whole} differs between stiff hair and resting guides");
    // The picture is 30 cm wide where the hair hangs, so 12 cm brings it out of the left third.
    assert!(sum(&seen[0], 0..80) > whole * 0.1 && sum(&seen[2], 0..80) < whole * 0.02, "the hair went along with its guides");
}

/// A body that is torn by a mistake somewhere else may look wrong, but it may never stop the card.
#[test]
fn a_strand_without_a_place_is_left_out() {
    let torn = |value: f32| guides(Affine3A::IDENTITY, Vec3::splat(value));
    let Some(seen) = pictures(Settle::Network(Quality::Whole), Affine3A::IDENTITY, 0.3, &[torn(f32::NAN), torn(f32::INFINITY), torn(1e20), torn(0.0)]) else {
        return;
    };
    assert!(seen[3].iter().all(|it| it.is_finite()) && sum(&seen[3], 0..256) > 10.0, "hair is back when its guides are");
}

#[test]
fn light_hair_gives_back_more_than_black_hair() {
    let light = |melanin| pictures(Settle::Patience(16), Affine3A::IDENTITY, melanin, &[vec![]]).map(|it| sum(&it[0], 0..256));
    let (Some(white), Some(black)) = (light(0.0), light(1.0)) else { return };
    assert!(white > black * 4.0 && black > 0.0, "white {white}, black {black}");
}

/// A face and its hair once came out of two exports while somebody swapped the files, and the card never finished the picture.
#[test]
fn hair_of_another_face_hangs_from_the_head_and_stops_nobody() {
    with_studio(Settle::Patience(4), |gpu, renderer| {
        let material =
            renderer.material(pack::Material { kind: "strand".into(), values: BTreeMap::from([("melanin".into(), vec![0.3])]), ..Default::default() });
        // A face of one triangle.
        let mut out = Writer::default();
        let points = [Vec3::new(-0.1, 0.02, 0.0), Vec3::new(0.1, 0.02, 0.0), Vec3::new(0.0, 0.02, 0.1)];
        out.put("points", "f32x3", &points)
            .put("frames", "u32x2", &[pack::frame(Vec3::NEG_Y, Vec3::X.extend(1.0)); 3])
            .put("uv", "f32x2", &[[0.0f32; 2]; 3])
            .put("indices", "u32", &[0u32, 1, 2]);
        let path = std::env::temp_dir().join(format!("heaven-face-{}", std::process::id()));
        let part = pack::MeshPart { slot: "all".into(), first: 0, count: 3, casts_shadow: true, ..Default::default() };
        out.save(
            &path,
            "mesh",
            &pack::Mesh { stamp: String::new(), parts: vec![part], min: points[0].into(), max: points[2].into(), influences: 0, bones: vec![] },
        )
        .unwrap();
        let face = renderer.shape(gpu, "face", &Blobs::open(&path).unwrap(), vec![material]).unwrap();
        std::fs::remove_file(path).unwrap();
        let look = || HairLook { material, width: 0.0001, root: 1.0, tip: 1.0 };
        let hairs: Vec<_> = [0, 1, 40_000_000]
            .map(|triangle| {
                let mut hair = curtain();
                hair.strands.iter_mut().for_each(|it| it.triangle = triangle);
                renderer.hair(gpu, "hair", &hair).unwrap()
            })
            .to_vec();
        let mut frame = Frame {
            camera: Camera::looking(Vec3::new(0.0, -0.6, 0.0), Vec3::ZERO, 0.5),
            lamps: vec![Lamp {
                kind: LampKind::Sphere,
                at: Vec3::new(0.3, -1.0, 0.5),
                ahead: Vec3::NEG_Z,
                power: Vec3::splat(4.0),
                radius: 0.05,
                reach: 100.0,
                shadow: true,
                people_only: false,
                mirrored: 1.0,
                housing: 0.0,
            }],
            ..Default::default()
        };
        frame.things = vec![Thing { id: 7, shape: face, place: Affine3A::IDENTITY, materials: vec![], bend: None, seen: false, shadow: false, person: true }];
        for shape in hairs {
            frame.hair =
                vec![Hair { id: 1, shape, place: Affine3A::IDENTITY, looks: vec![look()], guides: vec![], skin: Some(7), head: 1, seen: true, shadow: true }];
            frame.cut = true;
            for _ in 0..4 {
                renderer.draw(gpu, &frame).unwrap();
            }
            let light = renderer.read_light(gpu).unwrap();
            assert!(
                light.iter().all(|it| it.iter().all(|it| it.is_finite())) && light.iter().map(|it| it[0]).sum::<f32>() > 1.0,
                "there is hair in the picture"
            );
        }
        // What is let go gives its number to the next one.
        renderer.let_go(face);
        let mut again = Writer::default();
        again
            .put("points", "f32x3", &points)
            .put("frames", "u32x2", &[pack::frame(Vec3::NEG_Y, Vec3::X.extend(1.0)); 3])
            .put("uv", "f32x2", &[[0.0f32; 2]; 3])
            .put("indices", "u32", &[0u32, 1, 2]);
        let path = std::env::temp_dir().join(format!("heaven-face-again-{}", std::process::id()));
        again
            .save(
                &path,
                "mesh",
                &pack::Mesh {
                    stamp: String::new(),
                    parts: vec![pack::MeshPart { slot: "all".into(), first: 0, count: 3, ..Default::default() }],
                    min: points[0].into(),
                    max: points[2].into(),
                    influences: 0,
                    bones: vec![],
                },
            )
            .unwrap();
        assert_eq!(renderer.shape(gpu, "another", &Blobs::open(&path).unwrap(), vec![material]).unwrap(), face);
        std::fs::remove_file(path).unwrap();
    });
}
