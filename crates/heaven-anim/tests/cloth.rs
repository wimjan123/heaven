//! A skirt and a long coat through a real walk, judged by what somebody would see.

mod common;

use std::time::Instant;

use common::{Motion, Sheet, Skin, View, Wearer, raw_folder, skinned};
use glam::{Affine3A, Vec3};
use heaven_anim::{
    cloth::{Cloth, HIPS, Shift, carry},
    swing::Air,
};
use heaven_asset::{blob::Blobs, pack, raw};
use rayon::prelude::*;

struct Outfit {
    pack: pack::Cloth,
    motion: Motion,
    skin: Skin,
    wearer: Wearer,
    /// The drawn cloth: points, bones and triangles of what swings.
    drawn: Vec<Vec3>,
    bones: Vec<([u16; 8], [f32; 8])>,
    triangles: Vec<[u32; 3]>,
    whole: Wearer,
    /// How deep a point may go into the skin, in metres.
    deepest: f32,
}

impl Outfit {
    /// Nothing on a computer without the raw exports.
    fn open(name: &str, asset: &str, deepest: f32) -> Option<Self> {
        let path = raw_folder().join(format!("Game/Garments/{asset}.heav"));
        if !path.exists() || !Motion::path(name).exists() {
            eprintln!("no raw outfit or no recorded walk of {name} here");
            return None;
        }
        let pack = heaven_bake::cloth::bake(&path, &raw_folder().join(format!("Game/Cast/Bodies/SK_{name}.heav"))).unwrap();
        let file = Blobs::open(&path).unwrap();
        let head: raw::Cloth = file.header().unwrap();
        let motion = Motion::open(name);
        let names: Vec<String> = head.bones.iter().map(|b| b.name.clone()).collect();
        let weights: &[[u16; 8]] = file.get("weights").unwrap();
        Some(Self {
            wearer: Wearer::new(&motion, &head.bones, &pack.bones),
            whole: Wearer::new(&motion, &head.bones, &names),
            // Nothing below the hips is as far from the middle as an arm. Hands pass by cloth, so the motion has to give them room.
            skin: Skin::open(&motion, name, |p| p.z < 1.15 && p.x.abs() < 0.24),
            drawn: file.get::<[f32; 3]>("points").unwrap().iter().map(|p| Vec3::new(p[0], -p[1], p[2]) * 0.01).collect(),
            bones: file.get::<[u16; 8]>("joints").unwrap().iter().zip(weights).map(|(j, w)| (*j, w.map(|w| f32::from(w) / 65535.0))).collect(),
            triangles: file.get::<u32>("indices").unwrap().as_chunks::<3>().0.iter().map(|t| [t[0], t[2], t[1]]).collect(),
            pack,
            motion,
            deepest,
        })
    }

    /// Her calves brush past each other when she turns, and the hem that hangs between them goes into them for a moment.
    fn coat() -> Option<Self> {
        Self::open("ActorB", "Coat/OA_Coat", 0.025)
    }

    fn skirt() -> Option<Self> {
        Self::open("ActorA", "Skirt/OA_Skirt", 0.003)
    }

    fn cloth(&self) -> Cloth {
        let mut cloth = Cloth::new(self.pack.clone());
        cloth.settle(&self.motion.joints(&self.wearer, 0.0), &Air::default(), 0.5);
        cloth
    }

    /// How much each thread is longer than it was cut. Right under the fixed points it may be as long as the bones pull it.
    fn stretches(&self, points: &[Vec3], fitted: &[Vec3]) -> Vec<f32> {
        let most = self.pack.reach.iter().copied().fold(0.0, f32::max);
        let long = |points: &[Vec3], t: &pack::Link| points[t.ends[0] as usize].distance(points[t.ends[1] as usize]);
        let near = |t: &pack::Link| t.ends.iter().any(|i| self.pack.reach[*i as usize] < HIPS * most);
        self.pack.threads.iter().map(|t| long(points, t) / if near(t) { t.length.max(long(fitted, t)) } else { t.length } - 1.0).collect()
    }

    fn stretch(&self, points: &[Vec3], fitted: &[Vec3]) -> f32 {
        self.stretches(points, fitted).into_iter().fold(0.0, f32::max)
    }

    /// The cage on the bones, as it passed the pose test.
    fn fitted(&self, second: f32) -> Vec<Vec3> {
        let bones: Vec<_> = self.pack.joints.iter().zip(&self.pack.weights).map(|(j, w)| (*j, *w)).collect();
        let rest: Vec<Vec3> = self.pack.points.iter().map(|p| (*p).into()).collect();
        skinned(&rest, &bones, &self.motion.joints(&self.wearer, second))
    }

    fn free(&self) -> impl Iterator<Item = usize> + '_ {
        (0..self.pack.points.len()).filter(|i| self.pack.reach[*i] > 0.0)
    }
}

/// What somebody would see go wrong in a walk.
struct Walk {
    /// The most a thread is too long, and the share of all threads in all pictures that is more than 5 percent too long.
    stretch: f32,
    long: f32,
    /// The deepest point in the skin, in metres.
    deep: f32,
    fastest: f32,
    /// The cage each half second.
    seen: Vec<Vec<Vec3>>,
}

/// Seconds in which the recorded legs run through each other, and a little after. Cloth between them has nowhere to go.
fn crossed(outfit: &Outfit) -> Vec<f32> {
    let limb = |joints: &[Affine3A], name: &str| {
        let l = outfit.pack.limbs.iter().find(|l| outfit.pack.bones[l.joint as usize] == name).unwrap();
        let end = |p: [f32; 3]| joints[l.joint as usize].transform_point3(p.into());
        (end(l.from), end(l.to), l.thick)
    };
    (0..outfit.motion.frames)
        .map(|f| f as f32 / outfit.motion.fps)
        .filter(|second| {
            let joints = outfit.motion.joints(&outfit.wearer, *second);
            let ((a, b, thick), (c, d, _)) = (limb(&joints, "calf_l"), limb(&joints, "calf_r"));
            let steps = 24;
            let close = (0..=steps * steps).map(|i| a.lerp(b, (i / steps) as f32 / steps as f32).distance(c.lerp(d, (i % steps) as f32 / steps as f32)));
            close.fold(f32::MAX, f32::min) < thick
        })
        .collect()
}

fn walk(outfit: &Outfit, pictures: usize) -> Walk {
    let mut cloth = outfit.cloth();
    let crossed = crossed(outfit);
    let mut out = Walk { stretch: 0.0, long: 0.0, deep: 0.0, fastest: 0.0, seen: vec![] };
    let count = (outfit.motion.seconds() * pictures as f32) as usize;
    let mut last = cloth.points().to_vec();
    let mut when = (0.0, 0.0);
    let most = outfit.pack.reach.iter().copied().fold(0.0, f32::max);
    // Right under the fixed points the cloth is as close to the skin as the approved fit.
    let loose: Vec<usize> = (0..outfit.pack.points.len()).filter(|i| outfit.pack.reach[*i] > HIPS * most).collect();
    let mut threads = 0;
    for i in 1..=count {
        let second = i as f32 / pictures as f32;
        cloth.step(&outfit.motion.joints(&outfit.wearer, second), &Air::default(), 1.0 / pictures as f32);
        out.fastest = cloth.points().iter().zip(&last).map(|(a, b)| a.distance(*b) * pictures as f32).fold(out.fastest, f32::max);
        last.copy_from_slice(cloth.points());
        if i % (pictures / 2) == 0 {
            out.seen.push(last.clone());
        }
        if crossed.iter().any(|c| (-0.1..0.4).contains(&(second - c))) {
            continue;
        }
        let stretches = outfit.stretches(cloth.points(), &outfit.fitted(second));
        threads += stretches.len();
        out.long += stretches.iter().filter(|s| **s > 0.05).count() as f32;
        let stretch = stretches.into_iter().fold(0.0, f32::max);
        if stretch > out.stretch {
            (out.stretch, when.0) = (stretch, second);
        }
        if i % (pictures / 10) == 0 {
            let points: Vec<Vec3> = loose.iter().map(|i| cloth.points()[*i]).collect();
            let deep = outfit.skin.deep(&outfit.skin.posed(&outfit.motion.joints(&outfit.skin.wearer, second)), &points).into_iter().fold(0.0, f32::max);
            if deep > out.deep {
                (out.deep, when.1) = (deep, second);
            }
        }
    }
    out.long /= threads as f32;
    println!(
        "{pictures} pictures: stretch {:.1}% at {:.2} s, {:.3}% of the threads over 5%, {:.1} mm deep at {:.2} s, fastest {:.1} m/s",
        out.stretch * 100.0,
        when.0,
        out.long * 100.0,
        out.deep * 1000.0,
        when.1,
        out.fastest
    );
    out
}

/// How far the hem swings around its own middle place, seen from the fitted shape, in metres: the mean and nearly the most.
fn swing(outfit: &Outfit, points: impl Fn(usize) -> Vec<Vec3>) -> [f32; 3] {
    let most = outfit.pack.reach.iter().copied().fold(0.0, f32::max);
    let hem: Vec<usize> = outfit.free().filter(|i| outfit.pack.reach[*i] > 0.9 * most).collect();
    let bones: Vec<_> = outfit.pack.joints.iter().zip(&outfit.pack.weights).map(|(j, w)| (*j, *w)).collect();
    let rest: Vec<Vec3> = outfit.pack.points.iter().map(|p| (*p).into()).collect();
    let first = (outfit.motion.rest * outfit.motion.fps) as usize;
    let off: Vec<Vec<Vec3>> = (first - 1..outfit.motion.frames)
        .map(|f| {
            let fitted = skinned(&rest, &bones, &outfit.motion.joints(&outfit.wearer, f as f32 / outfit.motion.fps));
            let points = points(f);
            hem.iter().map(|i| points[*i] - fitted[*i]).collect()
        })
        .collect();
    let still = off[0].iter().map(|o| o.length()).sum::<f32>() / hem.len() as f32;
    let mut all = vec![];
    for k in 0..hem.len() {
        let middle = off.iter().map(|o| o[k]).sum::<Vec3>() / off.len() as f32;
        all.extend(off.iter().map(|o| o[k].distance(middle)));
    }
    all.sort_by(f32::total_cmp);
    [still, all.iter().sum::<f32>() / all.len() as f32, all[all.len() * 95 / 100]]
}

fn compare(outfit: &Outfit) -> [[f32; 3]; 2] {
    let mut cloth = outfit.cloth();
    let ours: Vec<Vec<Vec3>> = (0..outfit.motion.frames)
        .map(|f| {
            cloth.step(&outfit.motion.joints(&outfit.wearer, f as f32 / outfit.motion.fps), &Air::default(), 1.0 / outfit.motion.fps);
            cloth.points().to_vec()
        })
        .collect();
    let out = [swing(outfit, |f| ours[f].clone()), swing(outfit, |f| outfit.motion.chaos[f].clone())];
    for (who, [still, mean, most]) in ["ours ", "Chaos"].iter().zip(out) {
        println!("{who}: at rest {:.1} mm from the fit, hem swings {:.1} mm, 95% within {:.1} mm", still * 1e3, mean * 1e3, most * 1e3);
    }
    out
}

fn milliseconds(outfit: &Outfit) -> f32 {
    let mut cloth = outfit.cloth();
    let poses: Vec<_> = (0..outfit.motion.frames).map(|f| outfit.motion.joints(&outfit.wearer, f as f32 / outfit.motion.fps)).collect();
    let mut taken: Vec<f32> = poses
        .iter()
        .map(|pose| {
            let start = Instant::now();
            cloth.step(pose, &Air::default(), 1.0 / 60.0);
            start.elapsed().as_secs_f32() * 1e3
        })
        .collect();
    taken.sort_by(f32::total_cmp);
    println!("{:.3} ms for a picture, {:.3} ms when nobody else is busy", taken[taken.len() / 2], taken[taken.len() / 10]);
    // Others use this computer too, and the calmest tenth says most about the work itself.
    taken[taken.len() / 10]
}

/// A walk at 20, 60 and 144 pictures a second: the cloth keeps its length and stays out of the skin, and goes the same way.
fn walks_well(outfit: &Outfit) {
    let walks: Vec<Walk> = [20, 60, 144].into_par_iter().map(|pictures| walk(outfit, pictures)).collect();
    for walk in &walks {
        assert!(walk.stretch < 0.12, "a thread is {:.1}% too long", walk.stretch * 100.0);
        assert!(walk.long < 0.0001, "{:.3}% of the threads are more than 5% too long", walk.long * 100.0);
        assert!(walk.fastest < 45.0, "a point flies at {:.0} m/s", walk.fastest);
    }
    for (k, pictures) in [(0, 20), (2, 144)] {
        let apart: f32 = walks[k].seen.iter().zip(&walks[1].seen).flat_map(|(a, b)| a.iter().zip(b).map(|(a, b)| a.distance(*b))).sum::<f32>()
            / (walks[1].seen.len() * outfit.pack.points.len()) as f32;
        println!("{pictures} pictures: {:.1} mm from 60 on average", apart * 1e3);
        assert!(apart < 0.02, "at {pictures} pictures the cloth hangs {:.0} mm elsewhere", apart * 1e3);
    }
    assert!(walks.iter().all(|w| w.deep < outfit.deepest), "{:?} m deep", walks.iter().map(|w| w.deep).collect::<Vec<_>>());
}

#[test]
#[ignore = "requires external exports under HEAVEN_TEST_EXPORTS"]
fn the_skirt_walks_down_the_stairs() {
    let Some(outfit) = Outfit::skirt() else { return };
    walks_well(&outfit);
    let [ours, chaos] = compare(&outfit);
    assert!(ours[1] > 0.6 * chaos[1] && ours[1] < 1.6 * chaos[1], "it swings as much as the approved one");
}

#[test]
#[ignore = "requires external exports under HEAVEN_TEST_EXPORTS"]
fn the_coat_walks_and_turns() {
    let Some(outfit) = Outfit::coat() else { return };
    walks_well(&outfit);
}

/// Ten minutes of walking with a cut each time the recording starts over.
fn lasts(outfit: &Outfit) {
    let mut cloth = outfit.cloth();
    let poses: Vec<_> = (0..outfit.motion.frames).map(|f| outfit.motion.joints(&outfit.wearer, f as f32 / outfit.motion.fps)).collect();
    let mut first: Option<Vec<Vec3>> = None;
    for i in 0..600 * 60 {
        let f = i % poses.len();
        cloth.step(&poses[f], &Air::default(), 1.0 / 60.0);
        if f == poses.len() / 2 {
            let now = cloth.points().to_vec();
            let first = first.get_or_insert_with(|| now.clone());
            let apart = first.iter().zip(&now).map(|(a, b)| a.distance(*b)).fold(0.0, f32::max);
            assert!(apart < 0.05, "after {} s it hangs {apart} m elsewhere", i / 60);
        }
    }
}

#[test]
#[ignore = "requires external exports under HEAVEN_TEST_EXPORTS"]
fn the_skirt_lasts_ten_minutes() {
    if let Some(outfit) = Outfit::skirt() {
        lasts(&outfit);
    }
}

#[test]
#[ignore = "requires external exports under HEAVEN_TEST_EXPORTS"]
fn the_coat_lasts_ten_minutes() {
    if let Some(outfit) = Outfit::coat() {
        lasts(&outfit);
    }
}

/// She stands somewhere else from one picture to the next, in the middle of a stride.
#[test]
#[ignore = "requires external exports under HEAVEN_TEST_EXPORTS"]
fn nothing_pops_after_a_cut() {
    let Some(outfit) = Outfit::coat() else { return };
    let mut cloth = outfit.cloth();
    for second in [0.0, 4.0, 5.1, 7.9, 14.2, 15.7] {
        let away = Affine3A::from_rotation_translation(glam::Quat::from_rotation_z(second), Vec3::new(40.0 * second, -300.0, 3.0));
        let joints: Vec<Affine3A> = outfit.motion.joints(&outfit.wearer, second).iter().map(|joint| away * *joint).collect();
        cloth.settle(&joints, &Air::default(), 1.0);
        let mut last = cloth.points().to_vec();
        let fitted: Vec<Vec3> = outfit.fitted(second).iter().map(|p| away.transform_point3(*p)).collect();
        assert!(outfit.stretch(&last, &fitted) < 0.12, "at {second} s {:.0}%", outfit.stretch(&last, &fitted) * 100.0);
        let mut worst = [0.0f32; 2];
        for i in 0..30 {
            cloth.step(&joints, &Air::default(), 1.0 / 60.0);
            let mut all: Vec<f32> = cloth.points().iter().zip(&last).map(|(a, b)| a.distance(*b)).collect();
            all.sort_by(f32::total_cmp);
            // One point of a hem may still slip off a leg. In the last pose the legs run through each other, and cloth that is
            // caught between them never lies quite still.
            let moved = all[all.len() * 99 / 100];
            worst[usize::from(i > 9)] = moved.max(worst[usize::from(i > 9)]);
            assert!(moved < if second == 15.7 { 0.008 } else { 0.001 }, "picture {i} after the cut to {second} s jumps {:.1} mm", moved * 1e3);
            last.copy_from_slice(cloth.points());
        }
        println!("held at {second} s a point moves {:.1} mm a picture at most, and {:.1} mm later on", worst[0] * 1e3, worst[1] * 1e3);
    }
}

#[test]
#[ignore = "requires external exports under HEAVEN_TEST_EXPORTS"]
fn the_same_walk_gives_the_same_bits() {
    let Some(outfit) = Outfit::coat() else { return };
    let run = || {
        let mut cloth = outfit.cloth();
        (0..400).for_each(|f| cloth.step(&outfit.motion.joints(&outfit.wearer, 3.0 + f as f32 / 60.0), &Air::default(), 1.0 / 60.0));
        bytemuck::cast_slice::<_, u8>(cloth.shifts()).to_vec()
    };
    assert!(run() == run());
}

/// Standing still, the drawn cloth matches its fitted pose, and a pack round-trips cleanly.
#[test]
#[ignore = "requires external exports under HEAVEN_TEST_EXPORTS"]
fn a_pack_keeps_the_drawn_cloth() {
    let Some(outfit) = Outfit::skirt() else { return };
    let path = std::env::temp_dir().join(format!("heaven-skirt-{}.heav", std::process::id()));
    outfit.pack.save(&path).unwrap();
    let again = pack::Cloth::open(&path).unwrap();
    std::fs::remove_file(&path).unwrap();
    assert_eq!(
        (again.threads.len(), again.ties.len(), &again.bones, again.feel),
        (outfit.pack.threads.len(), outfit.pack.ties.len(), &outfit.pack.bones, outfit.pack.feel)
    );
    let mut cloth = Cloth::new(again);
    cloth.settle(&vec![Affine3A::IDENTITY; outfit.pack.bones.len()], &Air::default(), 1.0);
    let off = outfit.drawn.iter().zip(&outfit.pack.ties).map(|(p, tie)| carry(cloth.shifts(), tie, *p, Vec3::Z).0.distance(*p)).fold(0.0, f32::max);
    assert!(off < 0.004, "in the pose it was fitted in, it hangs {:.1} mm off", off * 1e3);
}

#[test]
#[ignore = "requires external exports under HEAVEN_TEST_EXPORTS"]
#[cfg(not(debug_assertions))]
fn half_a_millisecond_is_enough() {
    for outfit in [Outfit::coat(), Outfit::skirt()].into_iter().flatten() {
        assert!(milliseconds(&outfit) < 0.5);
    }
}

/// Rows: ours from the front, from the side, and Chaos from the same sides. One column for each moment.
fn sheet(name: &str, outfit: &Outfit, seconds: &[f32], middle: f32, tall: f32) {
    let (w, h) = (300, 330);
    let mut sheet = Sheet::new(w * seconds.len(), h * 4);
    let mut cloth = outfit.cloth();
    let swings: Vec<[u32; 3]> = outfit
        .triangles
        .iter()
        .copied()
        .filter(|t| t.iter().all(|i| outfit.pack.ties[*i as usize] != pack::Tie::default() || outfit.drawn[*i as usize].z > middle))
        .collect();
    for f in 0..outfit.motion.frames {
        let second = f as f32 / outfit.motion.fps;
        cloth.step(&outfit.motion.joints(&outfit.wearer, second), &Air::default(), 1.0 / outfit.motion.fps);
        let Some(column) = seconds.iter().position(|s| (s * outfit.motion.fps).round() as usize == f) else { continue };
        let joints = outfit.motion.joints(&outfit.skin.wearer, second);
        let posed = outfit.skin.posed(&joints);
        let pelvis = joints[outfit.skin.bone("pelvis")];
        let (at, ahead) =
            (pelvis.transform_point3(Vec3::new(0.0, 0.0, middle)), (pelvis.transform_vector3(Vec3::NEG_Y) * Vec3::new(1.0, 1.0, 0.0)).normalize());
        let fitted = outfit.fitted(second);
        let chaos: Vec<Shift> = outfit.motion.chaos[f]
            .iter()
            .zip(&fitted)
            .map(|(to, from)| Shift { from: from.extend(0.0).into(), to: to.extend(0.0).into(), turn: [0.0, 0.0, 0.0, 1.0] })
            .collect();
        let drawn = skinned(&outfit.drawn, &outfit.bones, &outfit.motion.joints(&outfit.whole, second));
        for (row, shifts) in [cloth.shifts(), &chaos].into_iter().enumerate() {
            let points: Vec<Vec3> = drawn.iter().zip(&outfit.pack.ties).map(|(p, tie)| carry(shifts, tie, *p, Vec3::Z).0).collect();
            for (k, into) in [-ahead, ahead.cross(Vec3::Z)].into_iter().enumerate() {
                let (tile, view) = ([column * w, (row * 2 + k) * h], View { middle: at, into: into - Vec3::Z * 0.15, tall });
                sheet.draw(tile, [w, h], &view, &posed, &outfit.skin.triangles, Vec3::new(0.95, 0.72, 0.62));
                sheet.draw(tile, [w, h], &view, &points, &swings, Vec3::new(0.42, 0.44, 0.52));
            }
        }
    }
    sheet.save(name);
}

#[test]
#[ignore = "pictures to look at"]
fn sheets() {
    rayon::join(
        || sheet("coat", &Outfit::coat().unwrap(), &[0.5, 3.6, 4.0, 4.4, 4.8, 5.5, 7.6, 14.3], 0.62, 1.25),
        || sheet("skirt", &Outfit::skirt().unwrap(), &[0.5, 1.5, 2.2, 3.0, 3.6, 4.4, 6.0, 8.0], 0.85, 0.62),
    );
}

#[test]
#[ignore = "numbers to tune with"]
fn report() {
    for (name, outfit) in [("coat", Outfit::coat().unwrap()), ("skirt", Outfit::skirt().unwrap())] {
        let p = &outfit.pack;
        println!(
            "{name}: {} points, {} threads, {} folds, {} tethers, {} layers, {:?}",
            p.points.len(),
            p.threads.len(),
            p.folds.len(),
            p.tethers.len(),
            p.layers.len(),
            p.feel
        );
        for l in &p.limbs {
            println!(
                "  {} thick {:.3}, {:.3} to {:.3}",
                p.bones[l.joint as usize],
                l.thick,
                l.radius.iter().copied().fold(1.0, f32::min),
                l.radius.iter().copied().fold(0.0, f32::max)
            );
        }
        milliseconds(&outfit);
        compare(&outfit);
        println!(
            "legs run through each other in these tenths of a second: {:?}",
            crossed(&outfit).iter().map(|s| (s * 10.0) as i32).collect::<std::collections::BTreeSet<_>>()
        );
        for pictures in [20, 60, 144] {
            walk(&outfit, pictures);
        }
    }
}
