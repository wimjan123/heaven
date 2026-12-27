//! Check ground in metres, cubic metres and newton seconds, without a renderer or a game.

use std::collections::BTreeMap;

use glam::{IVec2, Vec2, Vec3};
use heaven_anim::{
    BodyMass, Pose, Take, Touch,
    bed::{Bed, Limit, sinks},
    contact::footfalls,
    mannequin,
};
use heaven_asset::{Contact, Dent, Dents, Grain, Ground, Print, TILE};

mod steps;
use steps::{grounds, late, people};

fn step() -> Contact {
    Contact {
        from: 0.0,
        seconds: 0.25,
        at: Vec3::ZERO,
        normal: Vec3::Z,
        impulse: Vec3::NEG_Z * (60.0 * 9.81 * 0.25),
        print: Print { half: Vec2::new(0.045, 0.135), yaw: 0.0, oval: false },
        slip: Vec3::ZERO,
        source: 1,
        comes: None,
    }
}

#[test]
fn the_same_sole_goes_to_a_different_depth_in_each_ground() {
    let c = step();
    for (name, low, high) in [("powder_snow", 0.06, 0.11), ("dry_sand", 0.01, 0.03), ("packed_snow", 0.0, 0.015), ("turf", 0.0, 0.015), ("mud", 0.02, 0.06)] {
        let g = grounds().find(name).unwrap();
        let d = sinks(&g, &c);
        let mut bed = Bed::new(g, 0.004).with(&[c]);
        bed.at(c.until());
        let measured = -bed.high(Vec2::ZERO);
        assert!((low..high).contains(&d) && (low..high).contains(&measured));
        assert!(sinks(&g, &Contact { impulse: c.impulse * 1.1, ..c }) > d);
        assert!(sinks(&g, &Contact { print: Print { half: c.print.half * 1.1, ..c.print }, ..c }) < d);
        assert!(sinks(&Ground { bears: g.bears * 1.1, ..g }, &c) < d);
    }
}

#[test]
fn a_blow_spends_its_energy_and_cannot_press_through_the_layer() {
    let g = grounds().find("dry_sand").unwrap();
    let c = Contact { seconds: 0.0, impulse: Vec3::NEG_Z * 3.0, ..step() };
    let depth = sinks(&g, &c);
    let work = (g.bears + 0.5 * g.stiffens * depth) * depth * c.print.area();
    let mass = g.loose * g.density * c.print.area();
    assert!((work - 0.5 * c.presses().powi(2) / mass).abs() < 1e-5);
    assert_eq!(sinks(&g, &Contact { impulse: c.impulse * 1000.0, ..c }), g.loose);
    assert_eq!(sinks(&g, &Contact { impulse: -c.impulse, ..c }), 0.0);
    let mut bed = Bed::new(g, 0.004).with(&[c, Contact { from: 1.0, ..c }]);
    bed.at(0.0);
    let first = bed.high(Vec2::ZERO);
    bed.at(1.0);
    assert!(first < 0.0 && (bed.high(Vec2::ZERO) - first).abs() < -first * 0.25);
}

fn check_volume(g: Ground, dents: &Dents) -> f64 {
    let (mut down, mut up, mut packed) = (0.0f64, 0.0f64, 0.0f64);
    for d in dents.tiles.iter().flat_map(|t| t.dents.iter()) {
        assert!((0.0..=1.0).contains(&d.packed) && d.high >= -g.loose - 1e-6);
        down += f64::from((-d.high).max(0.0));
        up += f64::from(d.high.max(0.0));
        packed += f64::from(d.packed * g.loose);
    }
    // Packed depth records the cumulative cut, including material removed again after a bank slid in.
    let thrown = packed * f64::from((1.0 - g.packs) * g.throws / g.packs);
    assert!(down > 0.0 && up > 0.0 && packed > 0.0);
    (down - packed - up - thrown).abs() / down
}

fn check_edges(dents: &Dents, g: Ground) {
    let mut tiles = BTreeMap::new();
    for t in &dents.tiles {
        assert_eq!(t.dents.len(), TILE * TILE);
        assert!(tiles.last_key_value().is_none_or(|(last, _)| *last < (t.first.y, t.first.x)));
        tiles.insert((t.first.y, t.first.x), t);
    }
    for t in &dents.tiles {
        for (i, d) in t.dents.iter().enumerate() {
            if *d == Dent::default() {
                continue;
            }
            let p = t.first + IVec2::new((i % TILE) as i32, (i / TILE) as i32);
            for x in -1..=1 {
                for y in -1..=1 {
                    let delta = IVec2::new(x, y);
                    let q = p + delta;
                    let first = q.div_euclid(IVec2::splat(TILE as i32)) * TILE as i32;
                    let other = tiles.get(&(first.y, first.x)).expect("an outside square must be zero");
                    let local = (q - first).as_usizevec2();
                    let rise = (d.high - other.dents[local.y * TILE + local.x].high).abs();
                    let limit = g.slope.to_radians().tan() * dents.cell * delta.as_vec2().length();
                    assert!(g.sticks > 0.0 || rise <= limit + 1e-6, "{p} to {q}: {rise} > {limit}");
                }
            }
        }
    }
}

#[test]
fn overlapping_steps_conserve_material_and_have_no_seams_or_unstable_banks() {
    let all = grounds();
    for name in all.names() {
        let g = all.find(name).unwrap();
        if g.returns.is_some() {
            continue;
        }
        let mut bed = Bed::new(g, 0.004);
        for i in 0..6 {
            let mut c = step();
            c.from = i as f32 * 0.3;
            c.at = Vec3::new(0.22 + 0.023 * i as f32, -0.21, 0.0);
            c.slip = Vec3::new(0.01, -0.015, 0.0);
            c.print.oval = i % 2 == 0;
            c.print.yaw = 0.41 * i as f32;
            bed.press(c);
            let dents = bed.at(c.until());
            let error = check_volume(g, dents);
            assert!(error < 0.02, "{name} {i} volume error {error}");
            check_edges(dents, g);
        }
    }
}

#[test]
fn the_print_grows_without_running_ahead_of_the_slide_and_unchanged_tiles_keep_their_versions() {
    let g = grounds().find("powder_snow").unwrap();
    let c = Contact { from: 1.0, slip: Vec3::X * 0.6, ..step() };
    let mut bed = Bed::new(g, 0.004).with(&[c, Contact { from: 2.0, at: Vec3::Y * 2.0, ..step() }]);
    assert!(bed.at(1.0).tiles.is_empty());
    bed.at(1.125);
    let half = bed.high(Vec2::ZERO);
    assert!(half < 0.0 && bed.high(Vec2::X * 0.3) < 0.0 && bed.high(Vec2::X * 0.6) == 0.0);
    let first = bed.at(1.25).clone();
    assert!(bed.high(Vec2::ZERO) < half && bed.high(Vec2::X * 0.6) < 0.0);
    assert_eq!(bed.high(Vec2::Y * 2.0), 0.0);
    let later = bed.at(3.0);
    assert!(later.tiles.starts_with(&first.tiles) && later.tiles.len() > first.tiles.len());
}

#[test]
fn snapshots_partial_steps_and_live_steps_all_replay_bit_for_bit() {
    for name in ["dry_sand", "cushion"] {
        let g = grounds().find(name).unwrap();
        let steps: Vec<_> = (0..49)
            .map(|i| Contact { from: (i / 2) as f32 * 0.2, seconds: if i % 3 == 0 { 0.4 } else { 0.15 }, at: Vec3::X * (i as f32 * 0.03), ..step() })
            .collect();
        let mut live = Bed::new(g, 0.012);
        for c in &steps {
            live.press(*c);
            live.at(c.from + 0.05);
        }
        let mut reverse = steps.clone();
        reverse.reverse();
        let mut replay = Bed::new(g, 0.012).with(&reverse);
        for t in [10.0, 2.18, 0.14, 3.8, 1.42, 5.0, 0.0] {
            let mut fresh = Bed::new(g, 0.012).with(&steps);
            let expected = fresh.at(t);
            for actual in [live.at(t), replay.at(t)] {
                assert_eq!(actual.tiles.len(), expected.tiles.len());
                for (a, b) in actual.tiles.iter().zip(&expected.tiles) {
                    assert_eq!((a.first, a.version), (b.first, b.version));
                    assert!(bytemuck::cast_slice::<_, u8>(&a.dents) == bytemuck::cast_slice::<_, u8>(&b.dents));
                }
            }
        }
    }
}

#[test]
fn a_cushion_springs_back_and_sand_stays() {
    for name in ["cushion", "dry_sand"] {
        let g = grounds().find(name).unwrap();
        let mut bed = Bed::new(g, 0.004).with(&[step()]);
        bed.at(step().until());
        let full = bed.high(Vec2::ZERO);
        bed.at(step().until() + 7.0 * g.returns.unwrap_or(100.0));
        let ratio = bed.high(Vec2::ZERO) / full;
        if g.returns.is_some() {
            assert!((ratio - 1.0 / 128.0).abs() < 1e-5);
        } else {
            assert_eq!(ratio, 1.0);
        }
    }
}

#[test]
fn grains_wait_for_touch_fly_over_uneven_ground_and_stop_and_dust_goes_with_the_wind() {
    let g = grounds().find("powder_snow").unwrap();
    let c = Contact { from: 1.0, slip: Vec3::X * 0.04, ..step() };
    let mut bed = Bed::new(g, 0.004).with(&[c]);
    let under = |p: Vec2| p.x * 0.1 + (p.y * 20.0).sin() * 0.03;
    let sample = |bed: &Bed, t| {
        let mut grains = Vec::new();
        bed.grains(t, &under, Vec3::X, &mut grains);
        grains
    };
    assert!(sample(&bed, 0.99).is_empty());
    let first = sample(&bed, 1.2);
    assert!(!first.is_empty() && first.len() <= 96 && first.iter().any(|g| g.at.z > under(g.at.truncate()) + 0.01));
    for i in 0..32 {
        let t = 1.0 + i as f32 / 30.0;
        bed.at(t);
        for grain in sample(&bed, t) {
            let p = grain.at.truncate();
            assert!(grain.at.z >= under(p) + bed.high(p));
        }
    }
    let rest = sample(&bed, 5.0);
    assert!(!rest.is_empty() && rest.len() < first.len());
    assert_eq!(rest, sample(&bed, 10.0));
    assert_eq!(first, sample(&bed, 1.2));
    let dust = |t, wind| {
        let mut puffs = Vec::new();
        bed.puffs(t, wind, &mut puffs);
        puffs
    };
    assert!(dust(0.9, Vec3::ZERO).is_empty() && dust(5.0, Vec3::ZERO).is_empty());
    let early = dust(1.25, Vec3::ZERO);
    let later = dust(1.4, Vec3::X);
    assert!(!early.is_empty());
    for (a, b) in early.iter().zip(later) {
        assert!(a.id == b.id && b.radius > a.radius && b.thick < a.thick && b.at.z > a.at.z && b.at.x > a.at.x);
    }
}

#[test]
fn the_soles_carry_the_weight_standing_and_walking_on_either_rig() {
    for h in people() {
        let body = BodyMass::of(&h, 60.0);
        let standing = Take::new(h.skeleton.clone(), 24.0, vec![h.skeleton.rest(); 25]);
        let walking = late().take(&h, 3, 60.0);
        for take in [standing, walking] {
            let contacts = footfalls(&take, &h, &body, 7);
            assert!(contacts.iter().all(|c| c.source == 7 && c.is_sane() && c.seconds <= 1.0 / 30.0 && c.print.oval));
            let expected = 9.81 * body.total() * take.seconds();
            let received = contacts.iter().map(Contact::presses).sum::<f32>();
            assert!((received / expected - 1.0).abs() < 0.05);
            for sign in [-1.0, 1.0] {
                assert!(contacts.iter().any(|c| c.at.x * sign > 0.05));
            }
        }
        let mut rolling = Take::new(h.skeleton.clone(), 60.0, vec![h.skeleton.rest(); 5]);
        rolling.touches = vec![Touch::HEEL[0], Touch::BALL[0], Touch::HEEL[1], Touch::BALL[1], Touch::NONE];
        let parts = footfalls(&rolling, &h, &body, 2);
        assert_eq!(parts.len(), 4);
        for (i, c) in parts.iter().enumerate() {
            assert!(c.at.distance(h.sole(&h.still, i / 2)[i % 2]) < 1e-5);
        }
        rolling.touches.fill(Touch::NONE);
        assert!(footfalls(&rolling, &h, &body, 2).is_empty());
    }
}

#[test]
fn heavy_blows_and_scrapes_leave_sand_at_rest() {
    let g = grounds().find("dry_sand").unwrap();
    for cell in [0.004, 0.02] {
        let mut bed = Bed::new(g, cell);
        for i in 0..8 {
            let mut c = step();
            c.from = i as f32;
            c.seconds = 0.0;
            c.at.x = -0.024 * i as f32;
            c.print.oval = i % 2 == 0;
            c.print.yaw = 0.6 * i as f32;
            c.slip = Vec3::new(0.13, 0.19, 0.0);
            bed.press(c);
            let d = bed.at(c.from);
            assert!(check_volume(g, d) < 0.02);
            check_edges(d, g);
        }
    }
}

#[test]
fn a_point_between_four_cells_still_makes_a_print_and_pausing_keeps_the_same_tiles() {
    let g = grounds().find("powder_snow").unwrap();
    let mut c = step();
    c.at = Vec3::new(0.01, -0.01, 0.0);
    c.print.half = Vec2::splat(0.002);
    c.print.oval = true;
    let mut bed = Bed::new(g, 0.02).with(&[c]);
    let first = bed.at(0.1).clone();
    assert!(bed.high(c.at.truncate()) < 0.0);
    let paused = bed.at(0.1);
    assert!(std::sync::Arc::ptr_eq(&first.tiles[0].dents, &paused.tiles[0].dents));
    assert!(check_volume(g, paused) < 0.02);
    check_edges(paused, g);
}

#[test]
fn the_measured_speed_of_a_blow_sets_its_energy_even_when_the_mass_is_unknown() {
    let g = grounds().find("dry_sand").unwrap();
    let c = Contact { seconds: 0.03, impulse: Vec3::NEG_Z * 3.0, comes: Some(2.0), ..step() };
    let depth = sinks(&g, &c);
    let work = (g.bears + 0.5 * g.stiffens * depth) * depth * c.print.area();
    assert!((work - 3.0).abs() < 1e-5);
    assert_eq!(depth, sinks(&Ground { density: g.density * 3.0, ..g }, &c));
    assert!(sinks(&g, &Contact { comes: Some(3.0), ..c }) > depth);
}

#[test]
fn sand_follows_the_angle_of_the_print() {
    let g = grounds().find("dry_sand").unwrap();
    for cell in [0.002, 0.004] {
        let c = step();
        let mut straight = Bed::new(g, cell).with(&[c]);
        straight.at(1.0);
        for angle in [30.0f32, 45.0] {
            let yaw = angle.to_radians();
            let rotated = Contact { print: Print { yaw, ..c.print }, ..c };
            let mut turned = Bed::new(g, cell).with(&[rotated]);
            check_edges(turned.at(1.0), g);
            let mut errors = Vec::new();
            for y in -110..=110 {
                for x in -70..=70 {
                    let p = Vec2::new(x as f32, y as f32) * 0.002;
                    let a = straight.high(p);
                    let b = turned.high(Vec2::from_angle(yaw).rotate(p));
                    if a.abs().max(b.abs()) > 0.0001 {
                        errors.push((a - b).abs());
                    }
                }
            }
            errors.sort_by(f32::total_cmp);
            let rms = (errors.iter().map(|e| e * e).sum::<f32>() / errors.len() as f32).sqrt();
            let p95 = errors[errors.len() * 95 / 100];
            // The noise is fixed in the world. Allow 1 mm RMS and 2 mm at the 95th percentile.
            assert!(rms < 0.001 && p95 < 0.002);
        }
    }
}

#[test]
fn the_same_clods_stand_along_the_rim_at_two_and_four_millimetres() {
    for name in ["mud", "powder_snow", "soil"] {
        let g = grounds().find(name).unwrap();
        let mut fine = Bed::new(g, 0.002).with(&[step()]);
        let mut coarse = Bed::new(g, 0.004).with(&[step()]);
        fine.at(step().until());
        coarse.at(step().until());
        // Compare the changing crest height along both straight edges, away from the corners.
        let mut pairs = Vec::new();
        for sign in [-1.0, 1.0] {
            for y in -27..=27 {
                let crest = |bed: &Bed| (12..=28).map(|x| bed.high(Vec2::new(sign * x as f32, y as f32) * 0.004)).fold(0.0, f32::max);
                pairs.push(Vec2::new(crest(&fine), crest(&coarse)));
            }
        }
        let mean = pairs.iter().copied().sum::<Vec2>() / pairs.len() as f32;
        let mut variance = Vec2::ZERO;
        let mut covariance = 0.0;
        for pair in pairs {
            let d = pair - mean;
            variance += d * d;
            covariance += d.x * d.y;
        }
        let correlation = covariance / variance.element_product().sqrt();
        assert!(correlation > 0.90);
    }
}

/// Steps in a small place, two a second.
fn wander(count: usize) -> Vec<Contact> {
    (0..count).map(|i| Contact { from: i as f32 * 0.5, at: Vec3::new((i as f32 * 0.7).sin(), (i as f32 * 0.31).cos(), 0.0), ..step() }).collect()
}

fn scattered(bed: &Bed, second: f32) -> Vec<Grain> {
    let mut grains = Vec::new();
    bed.grains(second, &|_| 0.0, Vec3::ZERO, &mut grains);
    grains
}

#[test]
fn grains_lie_for_ever_in_a_scene_and_sink_away_in_a_game() {
    let g = grounds().find("powder_snow").unwrap();
    let steps = wander(500);
    let scene = Bed::new(g, 0.02).with(&steps);
    let limit = Limit::default();
    let game = scene.clone().limited(limit);
    let (all, some) = (scattered(&scene, 1000.0), scattered(&game, 1000.0));
    assert!(all.len() > 5000 && some.is_empty());
    // At any moment it has the youngest ones, and nothing that the scene does not have.
    for second in [0.2, 30.0, 170.3, 200.0, 249.9, 300.0, 440.0, 455.0] {
        let (all, some) = (scattered(&scene, second), scattered(&game, second));
        assert!(some.len() <= limit.most + 200, "{}", some.len());
        let skipped = all.iter().position(|it| some.first().is_some_and(|own| own.id == it.id)).unwrap_or(all.len());
        assert_eq!(some.iter().map(|it| it.id).collect::<Vec<_>>(), all[skipped..].iter().map(|it| it.id).collect::<Vec<_>>(), "{second}");
        assert!(second > 170.0 || some == all, "{second}");
    }
}

#[test]
fn no_grain_is_gone_before_it_is_under_the_ground() {
    let g = grounds().find("powder_snow").unwrap();
    for limit in [Limit { lies: 20.0, sinks: 5.0, most: 100_000 }, Limit { lies: 1000.0, sinks: 5.0, most: 400 }] {
        let mut bed = Bed::new(g, 0.02).with(&wander(100)).limited(limit);
        let mut before: BTreeMap<u64, Grain> = BTreeMap::new();
        let (mut gone, mut lowest) = (0, 0.0f32);
        for frame in 0..60 * 30 {
            let second = frame as f32 / 30.0;
            bed.at(second);
            let now: BTreeMap<u64, Grain> = scattered(&bed, second).into_iter().map(|it| (it.id, it)).collect();
            let lies = |it: &Grain| it.at.z - bed.high(it.at.truncate()).max(0.0);
            for (id, was) in &before {
                match now.get(id) {
                    // One that shrinks away is hardly there any more. The others are all under the ground.
                    None => {
                        let top = lies(was) + 0.5 * was.size;
                        assert!(top < 0.001 || was.size < 0.1 * g.grain, "{second}: its top is {top} m high, and it is {} m", was.size);
                        gone += usize::from(was.size >= 0.1 * g.grain);
                    }
                    Some(is) => lowest = lowest.min(lies(is)),
                }
            }
            before = now;
        }
        assert!(gone > 200 && lowest < 0.0 && before.len() <= limit.most);
    }
}

#[test]
fn what_is_forgotten_changes_nothing_that_comes_after_it() {
    for name in ["powder_snow", "cushion", "dry_sand"] {
        let g = grounds().find(name).unwrap();
        let limit = Limit { lies: 10.0, sinks: 4.0, most: 150 };
        let steps = wander(120);
        let mut whole = Bed::new(g, 0.02).with(&steps).limited(limit);
        // One gets them as they happen, and the other knows all of them and never looked.
        let mut live = Bed::new(g, 0.02).limited(limit);
        let mut ahead = Bed::new(g, 0.02).with(&steps).limited(limit);
        let mut same = |bed: &mut Bed, second: f32| {
            assert_eq!(scattered(bed, second), scattered(&whole, second), "{name} at {second}, before it is asked for");
            let (mine, other) = (bed.at(second).clone(), whole.at(second).clone());
            assert!(mine == other, "{name} at {second}");
            assert_eq!(scattered(bed, second), scattered(&whole, second), "{name} at {second}");
            let puffs = |bed: &Bed| {
                let mut puffs = Vec::new();
                bed.puffs(second, Vec3::X, &mut puffs);
                puffs
            };
            assert_eq!(puffs(bed), puffs(&whole));
        };
        for (i, it) in steps.iter().enumerate() {
            live.press(*it);
            let now = it.from + 0.1;
            live.forget(now - 1.0);
            // Nothing of what is still to come is in there yet, so only compare when that makes no other print.
            if i % 7 == 0 {
                same(&mut live, now);
            }
            if i % 31 == 0 {
                ahead.forget(now - 1.0);
                same(&mut ahead, now + 3.3);
                same(&mut ahead, now - 0.9);
            }
        }
        same(&mut live, 90.0);
    }
}

#[test]
fn a_contact_from_before_what_is_forgotten_still_leaves_its_print() {
    let g = grounds().find("powder_snow").unwrap();
    let mut bed = Bed::new(g, 0.02).with(&wander(60)).limited(Limit::default());
    bed.at(31.0);
    bed.forget(30.0);
    let far = Vec3::X * 5.0;
    bed.press(Contact { from: 1.0, at: far, ..step() });
    bed.at(31.0);
    let deep = bed.high(far.truncate());
    assert!(deep < -0.02);
    bed = bed.with(&[Contact { from: 2.0, at: far * 2.0, ..step() }, Contact { from: 40.0, at: far * 3.0, ..step() }]);
    bed.at(50.0);
    assert!([1.0, 2.0, 3.0].iter().all(|it| (bed.high(far.truncate() * *it) - deep).abs() < 0.02));
    // And an earlier second is no harm.
    bed.at(3.0);
    assert!(bed.high(far.truncate()) == deep && scattered(&bed, 3.0).iter().all(|it| it.at.is_finite()));
}

#[test]
fn what_came_down_in_a_hollow_lies_on_its_floor() {
    let all = grounds();
    for name in ["powder_snow", "dry_sand", "mud"] {
        let ground = all.find(name).unwrap();
        // A few steps beside each other, so that much of what flies up from one lands in another.
        let steps: Vec<Contact> = (0..6)
            .map(|index| {
                let mut c = step();
                c.from = index as f32;
                c.at += Vec3::new(0.11 * (index % 3) as f32, 0.2 * (index / 3) as f32, 0.0);
                c
            })
            .collect();
        let mut bed = Bed::new(ground, 0.004).with(&steps);
        let under = |at: Vec2| 0.1 * at.x;
        bed.at(30.0);
        let mut grains = Vec::new();
        bed.grains(30.0, &under, Vec3::ZERO, &mut grains);
        let over = |it: &heaven_asset::Grain| it.at.z - 0.5 * it.size - under(it.at.truncate()) - bed.high(it.at.truncate());
        let low = grains.iter().filter(|it| bed.high(it.at.truncate()) < -0.005).count();
        assert!(low > 5, "{name}: only {low} of {} came down in a hollow", grains.len());
        for it in &grains {
            assert!(over(it).abs() < 1e-4, "{name}: {it:?} is {:.1} mm over the ground", 1000.0 * over(it));
        }
    }
}

#[test]
fn a_foot_that_stands_throws_nothing_up_any_more() {
    let ground = grounds().find("powder_snow").unwrap();
    // One step in stretches of a thirtieth of a second, as `contact::footfalls` gives them.
    let stands: Vec<Contact> = (0..90)
        .map(|index| Contact {
            from: 1.0 + index as f32 / 30.0,
            seconds: 1.0 / 30.0,
            // It comes down at an ordinary speed, and then it stands.
            comes: Some(if index == 0 { 0.7 } else { 0.0 }),
            ..step()
        })
        .collect();
    let mut bed = Bed::new(ground, 0.01).with(&stands);
    let mut in_air = |second: f32| {
        bed.at(second);
        let mut grains = Vec::new();
        bed.grains(second, &|_| 0.0, Vec3::ZERO, &mut grains);
        grains.iter().filter(|it| it.at.z - 0.5 * it.size > bed.high(it.at.truncate()) + 0.002).count()
    };
    let lands = in_air(1.05);
    assert!(lands > 3, "only {lands} fly when the foot comes down");
    for second in [2.0, 2.5, 3.2, 3.9] {
        assert_eq!(in_air(second), 0, "at {second}");
    }
    // The same foot that slides on goes on throwing.
    let slides: Vec<Contact> = stands.iter().map(|c| Contact { at: c.at + Vec3::Y * (c.from - 1.0) * 3.0, slip: Vec3::Y * 3.0 / 30.0, ..*c }).collect();
    let mut bed = Bed::new(ground, 0.01).with(&slides);
    bed.at(3.0);
    let (mut grains, mut dust) = (Vec::new(), Vec::new());
    bed.grains(3.0, &|_| 0.0, Vec3::ZERO, &mut grains);
    bed.puffs(3.0, Vec3::ZERO, &mut dust);
    assert!(grains.iter().any(|it| it.at.z > 0.02) && !dust.is_empty());
}

fn supporting(rate: usize, speed: f32, hit: f32) -> Vec<Contact> {
    let seconds = 1.0 / rate as f32;
    (0..2 * rate)
        .map(|i| {
            let from = i as f32 * seconds;
            Contact {
                from,
                seconds,
                at: Vec3::Y * (from * speed),
                impulse: Vec3::NEG_Z * (60.0 * 9.81 * seconds),
                print: Print { oval: true, ..step().print },
                slip: Vec3::Y * (seconds * speed),
                comes: Some(if i == 0 { hit } else { 0.0 }),
                source: 1,
                ..step()
            }
        })
        .collect()
}

fn landing(rate: usize, heel: usize) -> Vec<Contact> {
    let h = mannequin::human();
    let body = BodyMass::of(&h, 60.0);
    let mut take = Take::new(h.skeleton.clone(), rate as f32, Vec::new());
    for i in 0..=rate {
        let mut bones = h.skeleton.rest().bones().to_vec();
        bones[h.pelvis as usize].at.z += (0.5 - i as f32 / rate as f32).max(0.0);
        take.poses.push(Pose::new(bones));
        take.touches.push(if i < rate / 2 {
            Touch::NONE
        } else if i < rate / 2 + heel {
            Touch::HEEL[0]
        } else {
            Touch(15)
        });
    }
    footfalls(&take, &h, &body, 1)
}

#[test]
fn the_same_motion_gives_the_same_depth_and_spray_at_any_rate() {
    for name in ["powder_snow", "dry_sand", "mud"] {
        let g = grounds().find(name).unwrap();
        for motion in ["standing", "sliding", "steady", "landing", "board"] {
            let mut measures = Vec::new();
            for rate in [30, 60, 90, 120, 240] {
                let (contacts, second, point) = match motion {
                    "standing" => (supporting(rate, 0.0, 0.0), 0.05, Vec2::ZERO),
                    "sliding" => (supporting(rate, 0.25, 0.5), 1.5, Vec2::Y * 0.375),
                    "steady" => (supporting(rate, 0.25, 0.0), 1.5, Vec2::Y * 0.375),
                    "landing" => {
                        let contacts = landing(rate, 1);
                        let heel = contacts[0].at.truncate();
                        (contacts, 0.55, heel)
                    }
                    _ => (
                        vec![Contact {
                            seconds: 1.0 / rate as f32,
                            impulse: Vec3::NEG_Z * (2.6 * 3.7),
                            print: Print { half: Vec2::new(0.045, 0.85), ..step().print },
                            comes: Some(3.7),
                            ..step()
                        }],
                        0.05,
                        Vec2::ZERO,
                    ),
                };
                let mut bed = Bed::new(g, 0.01).with(&contacts);
                bed.at(second);
                let mut dust = Vec::new();
                bed.puffs(second, Vec3::ZERO, &mut dust);
                let grains = scattered(&bed, second);
                let depth = -bed.high(point);
                let first = sinks(&g, &contacts[0]);
                assert!(depth > 0.0);
                assert_eq!(grains.is_empty(), motion == "standing");
                assert_eq!(dust.is_empty(), motion == "standing" || g.dust == 0.0);
                // The initial blow in the slide has one sample of impulse, which changes
                // with rate. The steady sliding depth, like standing, follows the pressure.
                let load = if motion == "sliding" { sinks(&g, &contacts[1]) } else { first };
                measures.push([load, depth, grains.len() as f32, dust.len() as f32]);
                let dents = bed.at(second).clone();
                bed.at(10.0);
                assert!(bed.at(second) == &dents);
                assert_eq!(scattered(&bed, second), grains);
                let mut replay = Vec::new();
                bed.puffs(second, Vec3::ZERO, &mut replay);
                assert_eq!(replay, dust);
            }
            for (i, tolerance) in [0.1, 0.1, 0.25, 0.25].into_iter().enumerate() {
                let low = measures.iter().map(|m| m[i]).fold(f32::INFINITY, f32::min);
                let high = measures.iter().map(|m| m[i]).fold(0.0, f32::max);
                assert!(high <= low * (1.0 + tolerance), "{name} {motion}: {measures:?}");
            }
        }
    }
}

#[test]
fn the_heel_catches_the_momentum_even_if_the_ball_joins_early() {
    for rate in [30usize, 60, 90, 120, 240] {
        for heel in [1, rate.div_ceil(60)] {
            let contacts = landing(rate, heel);
            let hit = contacts[0];
            assert!((hit.comes.unwrap() - 1.0).abs() < 0.001);
            // 60 kg stops falling at 1 m/s and bears its weight over the first 1/30 s.
            assert!((hit.presses() - 60.0 * (1.0 + 9.81 / 30.0)).abs() < 0.1, "{rate}: {hit:?}");
            let total = contacts.iter().map(Contact::presses).sum::<f32>();
            assert!((total - 60.0 * (1.0 + 9.81 * 0.5)).abs() < 0.2, "{rate}: {total}");
        }
    }
}

#[test]
fn standing_stays_quiet_even_when_the_earlier_pressures_are_forgotten() {
    let snow = grounds().find("powder_snow").unwrap();
    let h = mannequin::human();
    let body = BodyMass::of(&h, 60.0);
    let quiet = |bed: &mut Bed, t| {
        bed.at(t);
        let mut dust = Vec::new();
        bed.puffs(t, Vec3::ZERO, &mut dust);
        assert!(dust.is_empty() && scattered(bed, t).is_empty());
    };
    for rate in [30, 60, 90, 120, 240] {
        let take = Take::new(h.skeleton.clone(), rate as f32, vec![h.skeleton.rest(); rate + 1]);
        let mut bed = Bed::new(snow, 0.01).with(&footfalls(&take, &h, &body, 1));
        quiet(&mut bed, 0.05);
        bed.forget(0.7);
        quiet(&mut bed, 0.85);
        let mut stands = supporting(rate, 0.0, 0.8);
        let mut same = stands[1];
        for i in stands.len()..13 * rate {
            same.from = i as f32 / rate as f32;
            stands.push(same);
        }
        let mut dust = Bed::new(Ground { dust: 1.0, ..snow }, 0.02).with(&stands);
        dust.forget(2.5);
        quiet(&mut dust, 2.6);
        let mut game = Bed::new(snow, 0.02).limited(Limit { lies: 1.0, sinks: 0.5, most: 4096 }).with(&stands);
        game.forget(12.0);
        quiet(&mut game, 12.2);
    }
}

#[test]
fn a_late_contact_cannot_rewind_a_cushions_recovery_clock() {
    let cushion = grounds().find("cushion").unwrap();
    let press = Contact { comes: Some(0.0), ..step() };
    let steps: Vec<_> = (0..16).map(|i| Contact { from: i as f32 * 0.5, ..press }).collect();
    let mut control = Bed::new(cushion, 0.01).with(&steps);
    control.forget(7.75);
    let mut bed = control.clone();
    bed.press(Contact { from: 1.0, at: Vec3::X * 5.0, ..press });
    let next = Contact { from: 8.0, at: Vec3::X * 2.0, ..press };
    for b in [&mut bed, &mut control] {
        b.press(next);
        b.at(8.25);
    }
    assert!(bed.high(Vec2::X * 5.0) < -0.01);
    assert_eq!(bed.high(Vec2::ZERO), control.high(Vec2::ZERO));
}

#[test]
fn a_new_blow_in_an_existing_print_still_throws_grains_and_dust() {
    let snow = grounds().find("powder_snow").unwrap();
    let mut bed = Bed::new(snow, 0.01).with(&supporting(60, 0.0, 0.0));
    let hit = Contact { from: 2.0, seconds: 0.01, impulse: Vec3::NEG_Z * 3.0, comes: Some(2.0), ..step() };
    bed.press(hit);
    for second in [2.0, 2.05] {
        bed.at(second);
        let mut dust = Vec::new();
        bed.puffs(second, Vec3::ZERO, &mut dust);
        let grains = scattered(&bed, second);
        assert_eq!(grains.is_empty(), second == 2.0);
        assert_eq!(dust.is_empty(), second == 2.0);
    }
}

#[test]
fn the_wall_of_a_deep_print_crumbles_and_its_floor_stays_where_the_foot_is() {
    let g = Ground { crumbles: Some(58.0), ..grounds().find("powder_snow").unwrap() };
    let steepest = g.crumbles.unwrap().to_radians().tan();
    let half = Vec2::new(0.12, 0.12);
    let press = Contact { slip: Vec3::NEG_Z * 0.08, comes: Some(0.5), print: Print { half, yaw: 0.0, oval: true }, ..step() };
    for cell in [0.005, 0.01] {
        let mut bed = Bed::new(g, cell).with(&[Contact { at: Vec3::ZERO, ..press }]);
        bed.at(10.0);
        let high = |x: i32, y: i32| bed.high(Vec2::new(x as f32, y as f32) * cell);
        let many = (0.25 / cell) as i32;
        let mut most = 0.0f32;
        for y in -many..many {
            for x in -many..many {
                most = most.max(Vec2::new(high(x + 1, y) - high(x, y), high(x, y + 1) - high(x, y)).length() / cell);
            }
        }
        assert!(most < steepest * 1.08, "{} degrees at {cell}", most.atan().to_degrees());
        // Along the outline of what pressed there, up to the last square.
        for turn in 0..16 {
            let way = Vec2::from_angle(turn as f32 * std::f32::consts::TAU / 16.0);
            for share in [0.0, 0.5, 0.85] {
                let deep = -bed.high(way * half * share);
                assert!((0.074..0.081).contains(&deep), "{deep} at {share} of the way");
            }
        }
    }
}
