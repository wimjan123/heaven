//! Cloth and hair that swing, on shapes made up here: a curtain on a rail and a lock of hair on a head. Needs no exports, so it runs
//! everywhere.

use glam::{Affine3A, Quat, Vec3};
use heaven_anim::{cloth::Cloth, hair::Hair, swing::Air};
use heaven_asset::pack::{self, Limb, Link};

const PICTURE: f32 = 1.0 / 60.0;
/// Points across and down the curtain, and how far they are apart.
const SIDE: usize = 9;
const MESH: f32 = 0.05;

const fn slot(row: usize, column: usize) -> u32 {
    (row * SIDE + column) as u32
}

/// 40 by 40 cm, in the plane of X and Z. The upper row hangs on bone 0. `leg` is a bone of its own that stands behind it.
fn curtain(leg: Option<Limb>) -> pack::Cloth {
    let points: Vec<[f32; 3]> = (0..SIDE * SIDE).map(|i| [(i % SIDE) as f32 * MESH - 0.2, 0.0, 1.0 - (i / SIDE) as f32 * MESH]).collect();
    let link = |a: u32, b: u32| Link { ends: [a, b], length: Vec3::from(points[a as usize]).distance(points[b as usize].into()) };
    let cells = || (0..SIDE - 1).flat_map(|r| (0..SIDE - 1).map(move |c| (r, c)));
    let one = [1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
    pack::Cloth {
        feel: pack::ClothFeel { pull: 20.0, calm: 1.0, drag: 2.0, weight: 1.0, fold: 10.0, friction: 0.2 },
        bones: vec!["rail".into(), "leg".into()],
        triangles: cells().flat_map(|(r, c)| [[slot(r, c), slot(r + 1, c), slot(r, c + 1)], [slot(r, c + 1), slot(r + 1, c), slot(r + 1, c + 1)]]).collect(),
        joints: vec![[0; 8]; points.len()],
        weights: vec![one; points.len()],
        reach: (0..points.len()).map(|i| (i / SIDE) as f32 * 0.05).collect(),
        backstop: vec![[10.0, 0.0]; points.len()],
        gap: vec![0.005; points.len()],
        threads: (0..SIDE)
            .flat_map(|a| (0..SIDE - 1).flat_map(move |b| [(slot(a, b), slot(a, b + 1)), (slot(b, a), slot(b + 1, a))]))
            .map(|(a, b)| link(a, b))
            .collect(),
        folds: cells().map(|(r, c)| link(slot(r, c), slot(r + 1, c + 1))).collect(),
        tethers: (1..SIDE).flat_map(|r| (0..SIDE).map(move |c| (slot(r, c), slot(0, c)))).map(|(a, b)| link(a, b)).collect(),
        layers: vec![],
        coat_front: None,
        slit: vec![],
        palms: None,
        limbs: leg.into_iter().collect(),
        yields: false,
        ties: vec![],
        points,
    }
}

/// The curtain as it would be without swinging.
fn stiff(rail: Affine3A) -> Vec<Vec3> {
    curtain(None).points.iter().map(|p| rail.transform_point3((*p).into())).collect()
}

fn furthest(a: &[Vec3], b: &[Vec3]) -> f32 {
    assert_eq!(a.len(), b.len());
    a.iter().zip(b).map(|(a, b)| a.distance(*b)).fold(0.0, |most, it| if it.is_finite() { most.max(it) } else { f32::INFINITY })
}

/// Somebody pulls it 40 cm along Y in half a second, and leaves it there.
fn pulled(t: f32) -> Affine3A {
    let s = (t / 0.5).clamp(0.0, 1.0);
    Affine3A::from_translation(Vec3::Y * 0.4 * s * s * (3.0 - 2.0 * s))
}

#[test]
fn a_curtain_stays_behind_comes_after_and_hangs_still_again() {
    let pack = curtain(None);
    let mut cloth = Cloth::new(pack.clone());
    cloth.settle(&[pulled(0.0); 2], &Air::default(), 1.0);
    let (mut behind, mut longest) = (0.0f32, 0.0f32);
    for i in 1..=360 {
        let rail = pulled(i as f32 * PICTURE);
        cloth.step(&[rail; 2], &Air::default(), PICTURE);
        let hem = cloth.points()[slot(SIDE - 1, SIDE / 2) as usize].y;
        if i == 15 {
            behind = rail.translation.y - hem;
        }
        for thread in &pack.threads {
            let [a, b] = thread.ends.map(|k| cloth.points()[k as usize]);
            longest = longest.max(a.distance(b) / thread.length);
        }
        assert!(furthest(&cloth.points()[..SIDE], &stiff(rail)[..SIDE]) < 1e-4, "the upper row left its rail");
    }
    assert!(behind > 0.02, "the hem is only {:.1} mm behind", behind * 1e3);
    assert!(longest < 1.05, "a thread is {longest:.3} times as long as it was cut");
    let rests = cloth.points().to_vec();
    assert!(furthest(&rests, &stiff(pulled(9.0))) < 0.01, "it hangs {:.1} mm from its own shape", furthest(&rests, &stiff(pulled(9.0))) * 1e3);
    cloth.step(&[pulled(9.0); 2], &Air::default(), PICTURE);
    assert!(furthest(&rests, cloth.points()) < 5e-4, "and it never comes to rest");
}

#[test]
fn a_curtain_goes_along_with_a_cut_and_nothing_pops() {
    let mut cloth = Cloth::new(curtain(None));
    cloth.settle(&[Affine3A::IDENTITY; 2], &Air::default(), 1.0);
    let there = Affine3A::from_rotation_translation(Quat::from_rotation_z(2.0), Vec3::new(40.0, -300.0, 3.0));
    let mut last: Option<Vec<Vec3>> = None;
    for picture in 0..30 {
        cloth.step(&[there; 2], &Air::default(), PICTURE);
        assert!(furthest(cloth.points(), &stiff(there)) < 0.01, "picture {picture} after the cut");
        if let Some(last) = &last {
            assert!(furthest(cloth.points(), last) < 1e-3, "picture {picture} after the cut jumps");
        }
        last = Some(cloth.points().to_vec());
    }
}

#[test]
fn wind_lifts_a_curtain_and_a_leg_pushes_it_out_of_the_way() {
    let blown = |wind: Vec3| {
        let mut cloth = Cloth::new(curtain(None));
        cloth.settle(&[Affine3A::IDENTITY; 2], &Air { wind, ..Air::default() }, 3.0);
        cloth.points()[slot(SIDE - 1, SIDE / 2) as usize].y
    };
    let [calm, along, against] = [Vec3::ZERO, Vec3::Y * 6.0, Vec3::NEG_Y * 6.0].map(blown);
    assert!(calm.abs() < 0.005 && along > 0.03 && against < -0.03, "calm {calm}, along {along}, against {against}");

    // It starts 20 cm behind the cloth and ends 5 cm in front of where that hung.
    const THICK: f32 = 0.06;
    let (from, to) = (Vec3::new(0.0, -0.2, 0.3), Vec3::new(0.0, -0.2, 0.7));
    let leg = Limb { joint: 1, from: from.into(), to: to.into(), side: [1.0, 0.0, 0.0], thick: THICK, radius: [THICK; Limb::AROUND * Limb::ALONG] };
    let mut cloth = Cloth::new(curtain(Some(leg)));
    let step = |t: f32| [Affine3A::IDENTITY, Affine3A::from_translation(Vec3::Y * 0.25 * t.clamp(0.0, 1.0))];
    cloth.settle(&step(0.0), &Air::default(), 1.0);
    let mut deepest = 0.0f32;
    for i in 1..=90 {
        let joints = step(i as f32 * PICTURE);
        cloth.step(&joints, &Air::default(), PICTURE);
        let at = joints[1].transform_point3(from);
        for p in cloth.points() {
            deepest = deepest.max(THICK - p.distance(at.with_z(p.z.clamp(from.z, to.z))));
        }
    }
    assert!(deepest < 0.004, "the leg goes {:.1} mm through the cloth", deepest * 1e3);
    assert!(cloth.points()[slot(SIDE - 1, SIDE / 2) as usize].y > 0.08, "and it moved the cloth");
}

/// A collar is cut so close that a chin lies in it when nobody nods yet. It has to make room there too, and a coat has to keep its fit.
#[test]
fn a_collar_makes_room_for_a_chin_that_was_in_it_from_the_start() {
    const THICK: f32 = 0.06;
    let chin =
        Limb { joint: 1, from: [0.0, -0.04, 0.6], to: [0.0, -0.04, 0.8], side: [1.0, 0.0, 0.0], thick: THICK, radius: [THICK; Limb::AROUND * Limb::ALONG] };
    let out = |yields: bool| {
        let pack = pack::Cloth { yields, feel: pack::ClothFeel { pull: 600.0, calm: 20.0, ..curtain(None).feel }, ..curtain(Some(chin)) };
        let mut cloth = Cloth::new(pack);
        cloth.settle(&[Affine3A::IDENTITY; 2], &Air::default(), 1.0);
        cloth.points()[slot(SIDE - 2, SIDE / 2) as usize].y
    };
    assert!(out(true) > 0.02, "the collar stays in the chin: {}", out(true));
    assert!(out(false) < 0.005, "a coat keeps the fit that somebody approved: {}", out(false));
}

#[test]
fn two_minutes_of_swinging_stay_whole_and_come_out_the_same_twice() {
    let run = || {
        let mut cloth = Cloth::new(curtain(None));
        let mut most = 0.0f32;
        for i in 0..7200 {
            let t = i as f32 * PICTURE;
            let rail =
                Affine3A::from_rotation_translation(Quat::from_rotation_z((t * 1.3).sin()), Vec3::new((t * 2.1).sin() * 0.3, (t * 3.7).sin() * 0.2, 0.0));
            cloth.step(&[rail; 2], &Air::default(), PICTURE);
            most = most.max(furthest(cloth.points(), &stiff(rail)));
        }
        (most, cloth.points().iter().flat_map(|p| p.to_array().map(f32::to_bits)).collect::<Vec<_>>())
    };
    let (most, bits) = run();
    assert!(most > 0.02 && most < 0.45, "it swings {most} m from its own shape");
    assert_eq!(bits, run().1);
}

/// One lock of 30 cm that hangs from the crown of a head.
fn lock() -> pack::Guides {
    const EACH: usize = 12;
    let row = |k: usize| std::array::from_fn(|i| f32::from(i == k));
    pack::Guides {
        bones: vec!["head".into()],
        place: [row(0), row(1), row(2)],
        each: EACH,
        points: (0..EACH).map(|j| [0.09, 0.0, -0.3 * j as f32 / (EACH - 1) as f32]).collect(),
        joints: vec![[0; 8]],
        weights: vec![[1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0]],
        near: vec![[0; 4]],
        gap: vec![0.004; EACH],
        limbs: vec![],
    }
}

#[test]
fn a_lock_of_hair_stays_behind_keeps_its_length_and_comes_to_rest() {
    let guides = lock();
    let feel = pack::HairFeel { shape: 300.0, calm: 6.0, drag: 0.8, cling: 0.0, friction: 0.3, weight: 1.0 };
    let mut hair = Hair::new(&guides, feel).unwrap();
    hair.settle(&[pulled(0.0)], &Air::default(), 1.0);
    let at = |hair: &Hair| -> Vec<Vec3> { hair.points().iter().map(|p| Vec3::from_slice(&p.at)).collect() };
    let hung = at(&hair);
    let (mut behind, mut longest) = (0.0f32, 0.0f32);
    for i in 1..=360 {
        let head = pulled(i as f32 * PICTURE);
        hair.step(&[head], &Air::default(), PICTURE);
        let now = at(&hair);
        assert!(now[0].distance(head.transform_point3(guides.points[0].into())) < 1e-4, "the root left the head");
        if i == 15 {
            behind = head.translation.y - now[now.len() - 1].y;
        }
        for (a, b) in now.iter().zip(&now[1..]) {
            longest = longest.max((a.distance(*b) / (0.3 / 11.0) - 1.0).abs());
        }
    }
    assert!(behind > 0.02, "the tip is only {:.1} mm behind", behind * 1e3);
    assert!(longest < 0.02, "a piece of it is {:.1}% off its length", longest * 100.0);
    let there: Vec<Vec3> = hung.iter().map(|p| *p + Vec3::Y * 0.4).collect();
    assert!(furthest(&at(&hair), &there) < 0.003, "it hangs {:.1} mm from where it hung before", furthest(&at(&hair), &there) * 1e3);
}

#[test]
fn a_lock_of_hair_goes_along_with_a_cut() {
    let feel = pack::HairFeel { shape: 300.0, calm: 6.0, drag: 0.8, cling: 0.0, friction: 0.3, weight: 1.0 };
    let mut hair = Hair::new(&lock(), feel).unwrap();
    hair.settle(&[Affine3A::IDENTITY], &Air::default(), 1.0);
    let hung: Vec<Vec3> = hair.points().iter().map(|p| Vec3::from_slice(&p.at)).collect();
    let away = Vec3::new(40.0, -300.0, 3.0);
    let there: Vec<Vec3> = hung.iter().map(|p| *p + away).collect();
    for picture in 0..10 {
        hair.step(&[Affine3A::from_translation(away)], &Air::default(), PICTURE);
        let now: Vec<Vec3> = hair.points().iter().map(|p| Vec3::from_slice(&p.at)).collect();
        let off = furthest(&now, &there);
        assert!(off < 0.003, "picture {picture} after the cut is {:.1} mm off", off * 1e3);
    }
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
            let off = (at(a, j).distance(at(b, j)) - grown(a, j).distance(grown(b, j))).abs();
            assert!(off.is_finite(), "picture {i}: the braid is nowhere");
            worst = worst.max(off);
        }
    }
    println!("the locks of a braid move {:.1} mm to or from each other", worst * 1e3);
    // It is 24 mm thick. Without `stay_together` its locks come 13 mm apart, and it opens.
    assert!(worst < 0.008, "a braid opens {:.0} mm", worst * 1e3);
}
