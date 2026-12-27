//! Long hair down the stairs, judged by what somebody would see.

mod common;

use std::{sync::LazyLock, time::Instant};

use common::{Motion, Sheet, Skin, View, Wearer, raw_folder};
use glam::{Affine3A, Mat4, Vec3, Vec4};
use heaven_anim::{
    hair::{Hair, carry},
    swing::Air,
};
use heaven_asset::{blob::Blobs, pack, raw};
use heaven_bake::{cloth::Body, hair};
use rayon::prelude::*;

/// What hangs on her head: her own long hair, and two layers over it.
const LAYERS: [&str; 3] = ["Hair", "LayerA", "LayerB"];

struct Layer {
    pack: pack::Hair,
    wearer: Wearer,
    hair: Hair,
}

/// Baking takes seconds, and all tests look at the same hair.
static BAKED: LazyLock<Option<Baked>> = LazyLock::new(bake);

struct Baked {
    packs: Vec<pack::Hair>,
    skin: Body,
    skeleton: Vec<raw::Bone>,
}

/// Nothing on a computer without the raw exports.
fn bake() -> Option<Baked> {
    let path = |name: &str| raw_folder().join(format!("Game/{name}.heav"));
    if !path("Cast/BP_ActorA").exists() || !Motion::path("ActorA").exists() {
        eprintln!("no raw hair or no recorded walk here");
        return None;
    }
    let open = |name: &str| Body::open(&path(name)).unwrap();
    let face = open("Reference/ActorA/Face/SKM_ActorA_FaceMesh");
    let mut skin = open("Cast/Bodies/SK_ActorA");
    skin.wear(open("Reference/ActorA/Face/SKM_ActorA_FaceMesh"));
    let person: raw::Person = Blobs::open(&path("Cast/BP_ActorA")).unwrap().header().unwrap();
    let skeleton: raw::Skin = Blobs::open(&path("Cast/Bodies/SK_ActorA")).unwrap().header().unwrap();
    let sockets = face.clone();
    let wearer = hair::Wearer::new(face, skin.clone()).unwrap();
    let layer = |name: &&str| {
        let part = person.parts.iter().find(|p| p.name == **name).unwrap();
        let file = Blobs::open(&raw_folder().join(format!("{}.heav", part.asset.trim_start_matches('/')))).unwrap();
        let place = sockets.socket(&part.socket, &part.place).unwrap();
        hair::bake_on(&file, &wearer, place).unwrap()
    };
    Some(Baked { packs: LAYERS.par_iter().map(layer).collect(), skin, skeleton: skeleton.bones })
}

struct Head {
    motion: Motion,
    layers: Vec<Layer>,
    skin: Skin,
}

impl Head {
    fn recorded() -> Option<Self> {
        let Baked { packs, skin, skeleton } = BAKED.as_ref()?;
        let motion = Motion::open("ActorA");
        let layer = |pack: &pack::Hair| {
            let wearer = Wearer::new(&motion, skeleton, &pack.guides.bones);
            let mut hair = Hair::new(&pack.guides, pack.feel).unwrap();
            hair.settle(&motion.joints(&wearer, 0.0), &Air::default(), 0.5);
            assert!(hair.points().iter().all(|p| p.at.iter().chain(&p.turn).all(|it| it.is_finite())), "new hair is nowhere");
            Layer { pack: pack.clone(), wearer, hair }
        };
        let layers = packs.iter().map(layer).collect();
        // What lies far below the hair does not matter.
        let skin = Skin::of(&motion, skin.clone(), skeleton, |p| p.z > 1.0);
        Some(Self { motion, layers, skin })
    }

    fn joints(&self, layer: usize, second: f32) -> Vec<Affine3A> {
        self.motion.joints(&self.layers[layer].wearer, second)
    }

    fn step(&mut self, second: f32, seconds: f32) {
        for k in 0..self.layers.len() {
            let joints = self.joints(k, second);
            self.layers[k].hair.step(&joints, &Air::default(), seconds);
        }
    }

    fn posed(&self, second: f32) -> Vec<Vec3> {
        self.skin.posed(&self.motion.joints(&self.skin.wearer, second))
    }

    fn settle(&mut self, second: f32, away: Affine3A) {
        for k in 0..self.layers.len() {
            let joints: Vec<Affine3A> = self.joints(k, second).iter().map(|joint| away * *joint).collect();
            self.layers[k].hair.settle(&joints, &Air::default(), 2.0);
        }
    }

    fn points(&self) -> Vec<Vec3> {
        self.layers.iter().flat_map(|l| l.hair.points().iter().map(|p| Vec3::from_slice(&p.at))).collect()
    }
}

/// The points of a drawn strand, as the card places them.
fn drawn(layer: &Layer, strand: &pack::Strand, stiff: &Affine3A) -> Vec<Vec3> {
    let guides = &layer.pack.guides;
    layer.pack.points[strand.first as usize..][..usize::from(strand.count)]
        .iter()
        .map(|point| {
            let p = Vec3::from(strand.root) + Vec3::from(point.step.map(f32::from)) * (strand.span / 32767.0);
            if strand.shares == [0; 3] {
                return stiff.transform_point3(p);
            }
            let along = f32::from(point.along) / 255.0;
            let one = |(guide, share): (&u16, &u8)| {
                let here = usize::from(*guide) * guides.each..(usize::from(*guide) + 1) * guides.each;
                carry(&layer.hair.points()[here.clone()], &guides.points[here], along, p) * (f32::from(*share) / 255.0)
            };
            strand.guides.iter().zip(&strand.shares).map(one).sum()
        })
        .collect()
}

/// From the space of the hair to the bind pose.
fn placed(pack: &pack::Hair) -> Affine3A {
    let [x, y, z] = pack.guides.place.map(Vec4::from);
    Affine3A::from_mat4(Mat4::from_cols(x, y, z, Vec4::W).transpose())
}

/// The most any link is longer or shorter than it was grown.
fn lengths(layer: &Layer) -> f32 {
    let guides = &layer.pack.guides;
    let at = |i: usize| Vec3::from_slice(&layer.hair.points()[i].at);
    let grown = |i: usize| Vec3::from(guides.points[i]);
    (0..guides.points.len())
        .filter(|i| i % guides.each != 0)
        .map(|i| (at(i).distance(at(i - 1)) / grown(i).distance(grown(i - 1)) - 1.0).abs())
        .fold(0.0, f32::max)
}

struct Walk {
    fastest: f32,
    /// The deepest point in the skin, in metres, further than it was grown.
    deep: f32,
    /// How many points were looked at, and how many of them lay more than 3 mm in the skin.
    looked: usize,
    inside: usize,
    /// All points each half second.
    seen: Vec<Vec<Vec3>>,
}

fn walk(pictures: usize) -> Option<Walk> {
    let mut head = Head::recorded()?;
    // Hair grows out of the skin and lies on it, and some of it was grown into the neck.
    let grown = head.skin.deep(&head.posed(0.0), &head.points());
    let mut out = Walk { fastest: 0.0, deep: 0.0, looked: 0, inside: 0, seen: vec![] };
    let mut last = head.points();
    let mut when = 0.0;
    for i in 1..=(head.motion.seconds() * pictures as f32) as usize {
        let second = i as f32 / pictures as f32;
        head.step(second, 1.0 / pictures as f32);
        let now = head.points();
        out.fastest = now.iter().zip(&last).map(|(a, b)| a.distance(*b) * pictures as f32).fold(out.fastest, f32::max);
        let stretch = head.layers.iter().map(lengths).fold(0.0, f32::max);
        assert!(stretch < 0.001, "at {second} s hair is {:.1}% longer", stretch * 100.0);
        if i % (pictures / 2) == 0 {
            let each = head.layers[0].pack.guides.each;
            let deep = head.skin.deep(&head.posed(second), &now);
            for (deep, grown) in deep.iter().zip(&grown).enumerate().filter(|(k, _)| k % each > 2).map(|(_, both)| both) {
                if deep - grown > out.deep {
                    (out.deep, when) = (deep - grown, second);
                }
                out.inside += usize::from(deep - grown > 0.003);
                out.looked += 1;
            }
            out.seen.push(now.clone());
        }
        last = now;
    }
    println!(
        "{pictures} pictures: fastest {:.1} m/s, {:.2}% more than 3 mm in the skin, {:.1} mm at most at {when:.2} s",
        out.fastest,
        100.0 * out.inside as f32 / out.looked as f32,
        out.deep * 1e3
    );
    Some(out)
}

/// She looks down at the steps, and up again within a third of a second while she drops onto the next one. That once threw her
/// locks into the air, and left them hanging over her mouth.
#[test]
#[ignore = "requires external exports under HEAVEN_TEST_EXPORTS"]
fn looking_up_leaves_the_face_free() {
    let Some(mut head) = Head::recorded() else { return };
    let top = |layer: &Layer| layer.pack.guides.points.iter().map(|p| placed(&layer.pack).transform_point3((*p).into()).z).fold(f32::MIN, f32::max);
    let crown = head.layers.iter().map(top).fold(f32::MIN, f32::max);
    for k in 0..head.layers.len() {
        let still = head.joints(k, 0.0);
        let layer = &mut head.layers[k];
        let guides = &layer.pack.guides;
        let limb = |name: &str| guides.limbs.iter().find(|l| guides.bones[l.joint as usize] == name).unwrap();
        let skull = limb("head");
        let [left, right] = ["clavicle_l", "clavicle_r"].map(|name| Vec3::from(limb(name).to));
        let left = (left - right).reject_from(Vec3::Z).normalize();
        let front = left.cross(Vec3::Z);
        let pivot = Vec3::from(skull.from);
        let place = placed(&layer.pack);
        let grown: Vec<Vec3> = guides.points.iter().map(|p| place.transform_point3((*p).into())).collect();
        // Bent over by `angle`, everything from the head up.
        let pose = |angle: f32, drop: f32| -> Vec<Affine3A> {
            let bend =
                Affine3A::from_translation(pivot) * Affine3A::from_axis_angle(front.cross(Vec3::Z).normalize(), -angle) * Affine3A::from_translation(-pivot);
            let above = |name: &str| name == "head" || name.starts_with("FACIAL");
            guides
                .bones
                .iter()
                .zip(&still)
                .map(|(name, joint)| Affine3A::from_translation(Vec3::NEG_Z * drop) * *joint * if above(name) { bend } else { Affine3A::IDENTITY })
                .collect()
        };
        let forward = pose(1.0, 0.0)[skull.joint as usize].transform_point3(pivot + Vec3::Z).z;
        assert!(forward < pose(0.0, 0.0)[skull.joint as usize].transform_point3(pivot + Vec3::Z).z, "a nod lowers the crown");
        layer.hair.settle(&pose(0.0, 0.0), &Air::default(), 1.0);
        let mut highest = f32::MIN;
        for i in 0..150 {
            let t = i as f32 / 60.0;
            let up = ((t - 1.5) / 0.3).clamp(0.0, 1.0);
            let angle = 70f32.to_radians() * (t / 0.5).min(1.0) * (1.0 - up);
            let drop = 0.2 * ((t - 1.6) / 0.15).clamp(0.0, 1.0).powi(2);
            let joints = pose(angle, drop);
            layer.hair.step(&joints, &Air::default(), 1.0 / 60.0);
            let back = joints[skull.joint as usize].inverse();
            highest = layer.hair.points().iter().map(|p| back.transform_point3(Vec3::from_slice(&p.at)).z).fold(highest, f32::max);
        }
        assert!(highest < crown + 0.05, "{}: hair stands {:.0} cm over the crown", LAYERS[k], (highest - crown) * 100.0);
        let back = pose(0.0, 0.2)[skull.joint as usize].inverse();
        for (p, grown) in layer.hair.points().iter().zip(&grown) {
            let (p, grown) = (back.transform_point3(Vec3::from_slice(&p.at)) - pivot, *grown - pivot);
            let over_the_mouth = p.dot(front) > 0.09 && (-0.06..0.06).contains(&p.z) && p.dot(left).abs() < 0.025;
            assert!(
                !over_the_mouth || grown.dot(left).abs() < 0.04,
                "{}: a lock from {:.2} beside the face hangs {:.2} from its middle",
                LAYERS[k],
                grown.dot(left),
                p.dot(left)
            );
        }
    }
}

#[test]
#[ignore = "requires external exports under HEAVEN_TEST_EXPORTS"]
fn hair_walks_down_the_stairs() {
    let walks: Vec<Walk> = [20, 60, 144].into_par_iter().filter_map(walk).collect();
    let [slow, usual, fast] = &walks[..] else { return };
    for walk in &walks {
        assert!(walk.fastest < 12.0, "hair flies at {:.0} m/s", walk.fastest);
        // An ear or a cheek is finer than the measured head. A lock may lie in it for a moment.
        assert!(walk.inside * 200 < walk.looked, "{} of {} points are in the skin", walk.inside, walk.looked);
    }
    for (pictures, other) in [(20, slow), (144, fast)] {
        let all: Vec<f32> = other.seen.iter().zip(&usual.seen).flat_map(|(a, b)| a.iter().zip(b).map(|(a, b)| a.distance(*b))).collect();
        let apart = all.iter().sum::<f32>() / all.len() as f32;
        println!("{pictures} pictures: {:.1} mm from 60 on average", apart * 1e3);
        assert!(apart < 0.03, "at {pictures} pictures the hair hangs {:.0} mm elsewhere", apart * 1e3);
    }
}

/// Standing still, the hair matches the reference hairstyle.
#[test]
#[ignore = "requires external exports under HEAVEN_TEST_EXPORTS"]
fn hair_at_rest_is_the_hairstyle() {
    let Some(mut head) = Head::recorded() else { return };
    let still = vec![Affine3A::IDENTITY; 64];
    for (name, layer) in LAYERS.iter().zip(&mut head.layers) {
        layer.hair.settle(&still[..layer.pack.guides.bones.len()], &Air::default(), 1.0);
        let place = placed(&layer.pack);
        let mut off: Vec<f32> = layer
            .pack
            .strands
            .par_iter()
            .step_by(20)
            .flat_map_iter(|strand| {
                let stiff = pack::Strand { shares: [0; 3], ..*strand };
                drawn(layer, strand, &place).into_iter().zip(drawn(layer, &stiff, &place)).map(|(a, b)| a.distance(b)).collect::<Vec<_>>()
            })
            .collect();
        off.sort_by(f32::total_cmp);
        let (mean, most) = (off.iter().sum::<f32>() / off.len() as f32, off[off.len() * 99 / 100]);
        println!("{name}: {:.1} mm off on average, 99% within {:.1} mm", mean * 1e3, most * 1e3);
        assert!(mean < 0.005 && most < 0.03);
    }
}

#[test]
#[ignore = "requires external exports under HEAVEN_TEST_EXPORTS"]
fn nothing_pops_after_a_cut() {
    let Some(mut head) = Head::recorded() else { return };
    for second in [0.0, 3.4, 5.0, 6.5] {
        let away = Affine3A::from_rotation_translation(glam::Quat::from_rotation_z(second), Vec3::new(40.0 * second, -300.0, 3.0));
        head.settle(second, away);
        let mut last = head.points();
        let mut worst = [0.0f32; 2];
        for i in 0..30 {
            for k in 0..head.layers.len() {
                let joints: Vec<Affine3A> = head.joints(k, second).iter().map(|joint| away * *joint).collect();
                head.layers[k].hair.step(&joints, &Air::default(), 1.0 / 60.0);
            }
            let now = head.points();
            let mut all: Vec<f32> = now.iter().zip(&last).map(|(a, b)| a.distance(*b)).collect();
            all.sort_by(f32::total_cmp);
            worst[usize::from(i > 9)] = worst[usize::from(i > 9)].max(all[all.len() * 99 / 100]);
            last = now;
        }
        println!("held at {second} s 99 in 100 points move less than {:.1} mm a picture, and {:.1} mm later on", worst[0] * 1e3, worst[1] * 1e3);
        // Bent over, the tips of long locks may still sway a little. Standing, nothing moves.
        assert!(worst[0].max(worst[1]) < if second == 0.0 { 0.001 } else { 0.012 });
    }
}

#[test]
#[ignore = "requires external exports under HEAVEN_TEST_EXPORTS"]
fn hair_lasts_ten_minutes() {
    let Some(mut head) = Head::recorded() else { return };
    let frames = head.motion.frames;
    let poses: Vec<Vec<Vec<Affine3A>>> = (0..frames).map(|f| (0..3).map(|k| head.joints(k, f as f32 / 60.0)).collect()).collect();
    head.layers.par_iter_mut().enumerate().for_each(|(k, layer)| {
        let mut first: Option<Vec<Vec3>> = None;
        for i in 0..600 * 60 {
            layer.hair.step(&poses[i % frames][k], &Air::default(), 1.0 / 60.0);
            if i % frames == frames / 2 {
                let now: Vec<Vec3> = layer.hair.points().iter().map(|p| Vec3::from_slice(&p.at)).collect();
                let first = first.get_or_insert_with(|| now.clone());
                let apart = first.iter().zip(&now).map(|(a, b)| a.distance(*b)).sum::<f32>() / now.len() as f32;
                assert!(apart < 0.02, "after {} s it hangs {apart} m elsewhere", i / 60);
            }
        }
    });
}

#[test]
#[ignore = "requires external exports under HEAVEN_TEST_EXPORTS"]
fn the_same_walk_gives_the_same_bits() {
    let run = || {
        let mut head = Head::recorded()?;
        (0..200).for_each(|i| head.step(2.0 + i as f32 / 60.0, 1.0 / 60.0));
        Some(head.layers.iter().flat_map(|l| bytemuck::cast_slice::<_, u8>(l.hair.points()).to_vec()).collect::<Vec<u8>>())
    };
    let (a, b) = rayon::join(run, run);
    assert!(a == b);
}

/// A pack is small, comes back from the disk as it was, and any first part of it is an even part of the head.
#[test]
#[ignore = "requires external exports under HEAVEN_TEST_EXPORTS"]
fn a_pack_is_small_and_evenly_shuffled() {
    let Some(head) = Head::recorded() else { return };
    for (name, Layer { pack, .. }) in LAYERS.iter().zip(&head.layers) {
        println!(
            "{name}: {} strands of {:.1} points, {:.1} MB, {} guides",
            pack.strands.len(),
            pack.points.len() as f32 / pack.strands.len() as f32,
            pack.drawn_bytes() as f32 / 1e6,
            pack.guides.joints.len()
        );
        assert!(pack.drawn_bytes() < 25_000_000 && size_of::<pack::StrandPoint>() == 8);
        let long = |s: &pack::Strand| {
            let points = &pack.points[s.first as usize..][..usize::from(s.count)];
            points.windows(2).map(|p| Vec3::from(p[0].step.map(f32::from)).distance(Vec3::from(p[1].step.map(f32::from)))).sum::<f32>() * (s.span / 32767.0)
        };
        // Long hair hangs from the head, because the skin gives way with every frown.
        assert!(pack.strands.iter().all(|s| s.count > 1 && (long(s) > 0.028 || s.triangle != u32::MAX)), "a short strand grows on the face mesh");
        for group in &pack.groups {
            let strands = &pack.strands[group.first as usize..][..group.count as usize];
            let middle = |strands: &[pack::Strand]| strands.iter().map(|s| Vec3::from(s.root)).sum::<Vec3>() / strands.len() as f32;
            let off = middle(strands).distance(middle(&strands[..strands.len() / 10]));
            assert!(off < 0.002, "a tenth of {} lies {:.1} mm aside", group.name, off * 1e3);
        }
        let path = std::env::temp_dir().join(format!("heaven-hair-{name}-{}.heav", std::process::id()));
        pack.save(&path).unwrap();
        let again = pack::Hair::open(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert!(
            again.strands == pack.strands
                && again.points == pack.points
                && again.guides.points == pack.guides.points
                && again.guides.place == pack.guides.place
        );
    }
}

#[allow(dead_code)]
fn milliseconds(head: &mut Head) -> f32 {
    let poses: Vec<Vec<Vec<Affine3A>>> = (0..head.motion.frames).map(|f| (0..3).map(|k| head.joints(k, f as f32 / 60.0)).collect()).collect();
    let mut taken: Vec<f32> = poses
        .iter()
        .map(|poses| {
            let start = Instant::now();
            for (layer, pose) in head.layers.iter_mut().zip(poses) {
                layer.hair.step(pose, &Air::default(), 1.0 / 60.0);
            }
            start.elapsed().as_secs_f32() * 1e3
        })
        .collect();
    taken.sort_by(f32::total_cmp);
    println!("{:.3} ms for a picture, {:.3} ms when nobody else is busy", taken[taken.len() / 2], taken[taken.len() / 10]);
    // Others use this computer too, and the calmest tenth says most about the work itself.
    taken[taken.len() / 10]
}

#[test]
#[ignore = "requires external exports under HEAVEN_TEST_EXPORTS"]
#[cfg(not(debug_assertions))]
fn half_a_millisecond_is_enough() {
    if let Some(mut head) = Head::recorded() {
        assert!(milliseconds(&mut head) < 0.5);
    }
}

/// One column for each moment: from the front, from the side and from behind. The last rows have the hair stiff on the head.
#[test]
#[ignore = "pictures to look at"]
fn sheets() {
    let mut head = Head::recorded().unwrap();
    let seconds = [0.5, 1.7, 2.6, 3.4, 4.2, 5.0, 6.5, 8.5];
    let (w, h) = (300, 330);
    let mut sheet = Sheet::new(w * seconds.len(), h * 5);
    let colours = [Vec3::new(0.24, 0.2, 0.26), Vec3::new(0.3, 0.25, 0.32), Vec3::new(0.75, 0.1, 0.2)];
    for f in 0..head.motion.frames {
        let second = f as f32 / head.motion.fps;
        head.step(second, 1.0 / head.motion.fps);
        let Some(column) = seconds.iter().position(|s| (s * head.motion.fps).round() as usize == f) else { continue };
        let posed = head.posed(second);
        let joints = head.motion.joints(&head.skin.wearer, second);
        let (chest, skull) = (joints[head.skin.bone("spine_05")], joints[head.skin.bone("head")]);
        let at = chest.transform_point3(Vec3::new(0.0, 0.0, 1.5));
        let ahead = (chest.transform_vector3(Vec3::NEG_Y) * Vec3::new(1.0, 1.0, 0.0)).normalize();
        for (row, into) in [-ahead, ahead.cross(Vec3::Z), ahead, -ahead, ahead.cross(Vec3::Z)].into_iter().enumerate() {
            let (tile, view) = ([column * w, row * h], View { middle: at, into, tall: 0.62 });
            sheet.draw(tile, [w, h], &view, &posed, &head.skin.triangles, Vec3::new(0.95, 0.72, 0.62));
            for (layer, colour) in head.layers.iter().zip(colours) {
                let stiff = skull * placed(&layer.pack);
                let lines: Vec<Vec<Vec3>> = layer
                    .pack
                    .strands
                    .par_iter()
                    .step_by(6)
                    .map(|s| {
                        let still = pack::Strand { shares: [0; 3], ..*s };
                        drawn(layer, if row < 3 { s } else { &still }, &stiff)
                    })
                    .collect();
                lines.iter().for_each(|line| sheet.line(tile, [w, h], &view, line, colour));
            }
        }
    }
    sheet.save("hair");
}

/// All of her turned over around her hips, as somebody who leans over a bed or lies in it. Her hair knows no floor.
fn turned(layer: &mut Layer, degrees: f32, seconds: f32) -> Affine3A {
    let hips = Vec3::Z;
    let bend = Affine3A::from_translation(hips) * Affine3A::from_rotation_x(degrees.to_radians()) * Affine3A::from_translation(-hips);
    layer.hair.settle(&vec![bend; layer.pack.guides.bones.len()], &Air::default(), seconds);
    bend
}

/// What somebody sees of a hairstyle in another pose than the one it was made in.
struct Hangs {
    /// The furthest that hair rises over the crown, as she sees it herself.
    stands: f32,
    /// How far the first 4 cm of a strand lie from where they were grown, for 99 in 100.
    roots: f32,
    /// The ends of long hair that touch nothing: which part of the way they go is down, on average. It was `before` when they
    /// went along stiffly.
    down: f32,
    before: f32,
    /// Links that touch nothing. What lies on her back or on her face cannot hang.
    free: usize,
}

fn hangs(layer: &mut Layer, skin: &Skin, worn: &[Vec3], degrees: f32) -> Hangs {
    let bend = turned(layer, degrees, 1.0);
    let (place, back) = (placed(&layer.pack), bend.inverse());
    let guides = &layer.pack.guides;
    let grown: Vec<Vec3> = guides.points.iter().map(|p| place.transform_point3((*p).into())).collect();
    let now: Vec<Vec3> = layer.hair.points().iter().map(|p| Vec3::from_slice(&p.at)).collect();
    assert!(now.iter().all(|p| p.is_finite()), "hair is nowhere");
    let crown = grown.iter().map(|p| p.z).fold(f32::MIN, f32::max);
    // She is stiff in this, so her body is where it was modelled when the hair is turned back.
    let clear = skin.clear(worn, &now.iter().map(|p| back.transform_point3(*p)).collect::<Vec<_>>());
    let mut out = Hangs { stands: f32::MIN, roots: 0.0, down: 0.0, before: 0.0, free: 0 };
    let mut roots = vec![];
    for ((now, grown), clear) in now.chunks_exact(guides.each).zip(grown.chunks_exact(guides.each)).zip(clear.chunks_exact(guides.each)) {
        let mut far = 0.0;
        for j in 1..guides.each {
            far += grown[j].distance(grown[j - 1]);
            let mine = back.transform_point3(now[j]);
            out.stands = out.stands.max(mine.z - crown);
            if far < 0.04 {
                roots.push(mine.distance(grown[j]));
            }
            // Hair between her chin and her chest lies on both, so only what is below its last hold counts.
            if far > 0.25 && clear[j - 1..].iter().all(|it| *it > 0.03) {
                out.down -= (now[j] - now[j - 1]).normalize().z;
                out.before -= bend.transform_vector3(grown[j] - grown[j - 1]).normalize().z;
                out.free += 1;
            }
        }
    }
    roots.sort_by(f32::total_cmp);
    out.roots = roots[roots.len() * 99 / 100];
    (out.down, out.before) = (out.down / out.free.max(1) as f32, out.before / out.free.max(1) as f32);
    out
}

/// Everything that is wrong at once, because one style that is right says little about the others.
fn judge(degrees: &[f32]) {
    let Some(mut head) = Head::recorded() else { return };
    let mut wrong = vec![];
    for (name, layer) in LAYERS.iter().zip(&mut head.layers) {
        for degrees in degrees {
            let it = hangs(layer, &head.skin, head.skin.modelled(), *degrees);
            println!(
                "{name} at {degrees}: {:.1} cm over the crown, roots {:.1} mm off, {} free ends {:.2} down and stiffly {:.2}",
                it.stands * 100.0,
                it.roots * 1e3,
                it.free,
                it.down,
                it.before
            );
            // Hair that falls back over the crown of somebody who lies may be over it.
            if it.stands > 0.015 && *degrees > 0.0 {
                wrong.push(format!("at {degrees} {name} stands {:.1} cm over the crown", it.stands * 100.0));
            }
            if it.roots > 0.012 {
                wrong.push(format!("at {degrees} {name} leaves the head at its roots by {:.1} mm", it.roots * 1e3));
            }
            // A few loose tips are no hairstyle that hangs.
            // Leaning over, all of it hangs. When she lies, locks that were grown before her chest turn towards the ground and keep a
            // part of their shape. Hair that is loose enough to fall all the way frays when she leans over.
            let least = if *degrees > 0.0 { it.before.max(0.6) } else { it.before + 0.25 };
            if it.free > 30 && it.down < least {
                wrong.push(format!("at {degrees} the ends of {name} go {:.2} down", it.down));
            }
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[test]
#[ignore = "requires external exports under HEAVEN_TEST_EXPORTS"]
fn leaning_over_leaves_no_lock_standing() {
    judge(&[30.0, 60.0, 90.0]);
}

/// Three locks around each other, 40 cm long, on somebody who bends over, shakes her head and bends back.
#[test]
fn a_braid_stays_a_braid() {
    const EACH: usize = 12;
    let lock = |g: usize| {
        (0..EACH).map(move |j| {
            let (down, turn) = (j as f32 / (EACH - 1) as f32 * 0.4, (g as f32 / 3.0 + j as f32 / 5.0) * std::f32::consts::TAU);
            [0.09 + 0.012 * turn.cos(), 0.008 * turn.sin(), -down]
        })
    };
    let row = |k: usize| std::array::from_fn(|i| f32::from(i == k));
    let guides = pack::Guides {
        bones: vec!["head".into()],
        place: [row(0), row(1), row(2)],
        each: EACH,
        points: (0..3).flat_map(lock).collect(),
        joints: vec![[0; 8]; 3],
        weights: vec![[1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]; 3],
        near: vec![[1, 2, 0, 0], [0, 2, 1, 1], [0, 1, 2, 2]],
        gap: vec![0.004; 3 * EACH],
        limbs: vec![],
    };
    let mut hair = Hair::new(&guides, pack::HairFeel { shape: 3000.0, calm: 16.0, drag: 0.8, cling: 12.0, friction: 0.3, weight: 1.0 }).unwrap();
    let air = Air::default();
    hair.settle(&[Affine3A::IDENTITY], &air, 1.0);
    let mut worst = 0.0f32;
    for i in 0..240 {
        let t = i as f32 / 60.0;
        let bend = Affine3A::from_rotation_x(60f32.to_radians() * (t * 2.0).min(1.0) * (4.0 - t).min(1.0)) * Affine3A::from_rotation_z((t * 10.0).sin() * 0.6);
        hair.step(&[bend], &air, 1.0 / 60.0);
        let at = |g: usize, j: usize| Vec3::from_slice(&hair.points()[g * EACH + j].at);
        let grown = |g: usize, j: usize| Vec3::from(guides.points[g * EACH + j]);
        for (a, b, j) in (0..3).flat_map(|a| (0..a).flat_map(move |b| (2..EACH).map(move |j| (a, b, j)))) {
            worst = worst.max((at(a, j).distance(at(b, j)) - grown(a, j).distance(grown(b, j))).abs());
        }
    }
    println!("the locks of a braid move {:.1} mm to or from each other", worst * 1e3);
    // It is 24 mm thick. Without `stay_together` its locks come 13 mm apart, and it opens.
    assert!(worst < 0.008, "a braid opens {:.0} mm", worst * 1e3);
}

#[test]
#[ignore = "requires external exports under HEAVEN_TEST_EXPORTS"]
fn lying_down_hair_falls_back() {
    judge(&[-90.0]);
}
