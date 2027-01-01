use glam::Quat;

use super::*;

/// A floor of ten metres with a wall two metres to the north, that is turned a little.
fn room() -> Solids {
    let fetch: Fetch = Arc::new(|name| {
        Some(if name == "floor" { Shape::block(vec3(0.0, 0.0, -0.1), vec3(10.0, 10.0, 0.2)) } else { Shape::block(Vec3::Z, vec3(4.0, 0.2, 2.0)) })
    });
    let mut made = Solids::new(fetch);
    made.stand("floor", Affine3A::IDENTITY, (vec3(-5.0, -5.0, -0.2), vec3(5.0, 5.0, 0.0)), false);
    made.stand(
        "wall",
        Affine3A::from_rotation_translation(Quat::from_rotation_z(0.3), vec3(0.0, 2.0, 0.0)),
        (vec3(-2.0, -0.1, 0.0), vec3(2.0, 0.1, 2.0)),
        false,
    );
    made.stand("wall", Affine3A::from_translation(vec3(4.0, 0.0, 0.0)), (vec3(-2.0, -0.1, 0.0), vec3(2.0, 0.1, 2.0)), true);
    made.ready();
    made
}

#[test]
fn a_look_ends_at_the_wall_and_not_behind_it() {
    let room = room();
    let hit = room.ray(Vec3::Z, vec3(0.0, 4.0, 1.0), &|_| false).unwrap();
    assert!((hit.share * 4.0 - (2.0 - 0.1 / 0.3_f32.cos())).abs() < 1e-3 && hit.piece == 1, "{hit:?}");
    assert!(room.clear(Vec3::Z, vec3(0.0, 4.0, 1.0), &|piece| piece == 1));
    assert!(room.clear(Vec3::Z, vec3(0.0, 1.0, 1.0), &|_| false) && room.clear(vec3(0.0, 0.0, 2.5), vec3(0.0, 4.0, 2.5), &|_| false));
}

#[test]
fn a_body_is_pushed_out_of_a_wall_and_walks_on_a_floor() {
    let room = room();
    let body: Body = [(0.28, 0.6, 0.22), (0.6, 1.25, 0.32), (1.25, 1.52, 0.22)];
    let feet = vec3(0.0, 1.75, 0.0);
    let way = room.push(feet, &body, &|_| false).unwrap();
    assert!(room.push(feet + (way * 1.001).extend(0.0), &body, &|_| false).is_none(), "{way}");
    assert!(way.y < 0.0 && room.push(Vec3::ZERO, &body, &|_| false).is_none());
    assert_eq!(room.floor(vec3(0.0, 0.0, 0.1), 0.3, 0.3, 0.1).unwrap(), Floor { high: 0.0, piece: 0 });
    assert!(room.floor(vec3(-5.2, 0.0, 0.0), 0.3, 0.3, 0.1).is_none() && room.floor(vec3(-5.05, 0.0, 0.0), 0.3, 0.3, 0.1).is_some());
}

#[test]
fn what_moves_is_solid_where_it_is_now() {
    let mut room = room();
    let (from, to) = (vec3(4.0, -1.0, 1.0), vec3(4.0, 1.0, 1.0));
    assert!(!room.clear(from, to, &|_| false));
    room.shift(2, Affine3A::from_translation(vec3(4.0, 3.0, 0.0)));
    assert!(room.clear(from, to, &|_| false) && !room.clear(from, vec3(4.0, 4.0, 1.0), &|_| false));
    room.hide(2, true);
    assert!(room.clear(from, vec3(4.0, 4.0, 1.0), &|_| false));
}

#[test]
fn a_slope_is_a_floor_and_a_steep_one_a_wall() {
    for (degrees, walks) in [(30.0_f32, true), (60.0, false)] {
        let fetch: Fetch = Arc::new(|_| Some(Shape::block(vec3(0.0, 0.0, -0.1), vec3(8.0, 8.0, 0.2))));
        let mut made = Solids::new(fetch);
        made.stand("ramp", Affine3A::from_rotation_x(degrees.to_radians()), (vec3(-4.0, -4.0, -0.2), vec3(4.0, 4.0, 0.0)), false);
        made.ready();
        let body: Body = [(0.28, 0.6, 0.22), (0.6, 1.25, 0.32), (1.25, 1.52, 0.22)];
        assert_eq!(made.floor(Vec3::ZERO, 0.28, 0.28, 0.0).is_some(), walks);
        assert_eq!(made.push(Vec3::ZERO, &body, &|_| false).is_none(), walks, "{degrees}");
    }
}

/// The same numbers every time, from 0 to 1.
fn numbers(seed: u32) -> impl FnMut() -> f32 {
    let mut state = seed;
    move || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        (state >> 8) as f32 / (1u32 << 24) as f32
    }
}

/// The first thing on a way when somebody tries every triangle of everything that is there.
fn by_hand(made: &Solids, from: Vec3, to: Vec3, skip: &dyn Fn(usize) -> bool) -> f32 {
    let there = (0..made.len()).filter(|it| !made.is_away(*it) && !skip(*it));
    let all = there.flat_map(|it| made.shape(it).triangles().iter().map(move |corners| corners.map(|at| made.place(it).transform_point3(at))));
    all.filter_map(|it| meets(from, to - from, &it)).fold(1.0, f32::min)
}

#[test]
fn every_question_has_the_answer_of_somebody_who_tries_everything() {
    let mut dice = numbers(7);
    let half = vec3(0.6, 0.3, 1.0);
    let mut made = Solids::new(Arc::new(move |_: &str| Some(Shape::block(Vec3::ZERO, half * 2.0))));
    let mut somewhere = || {
        let turn = Quat::from_rotation_z(dice() * 6.0) * Quat::from_rotation_x(dice());
        Affine3A::from_rotation_translation(turn, vec3(dice(), dice(), dice() * 0.2) * 40.0)
    };
    let stand = |made: &mut Solids, count: usize, place: &mut dyn FnMut() -> Affine3A| {
        for index in 0..count {
            made.stand("post", place(), (-half, half), index % 4 > 0);
        }
    };
    stand(&mut made, 400, &mut somewhere);
    // Some stand elsewhere before the trees are there, as an open door does.
    (0..20).for_each(|it| made.shift(it * 3, somewhere()));
    let mut roll = numbers(99);
    let mut check = |made: &Solids, loose: usize, when: &str| {
        assert_eq!(made.loose.len(), loose, "{when}");
        let mut hits = 0;
        for _ in 0..300 {
            let [from, to] = [(); 2].map(|()| vec3(roll(), roll(), roll() * 0.2) * 40.0);
            for skip in [&(|_| false) as &dyn Fn(usize) -> bool, &|it| it % 5 == 0] {
                let (found, wants) = (made.ray(from, to, skip), by_hand(made, from, to, skip));
                let share = found.map_or(1.0, |it| it.share);
                assert!((share - wants).abs() < 1e-3, "{when}: {found:?} and not {wants}");
                assert!(found.is_none_or(|it| !made.is_away(it.piece) && !skip(it.piece)), "{when}");
                hits += usize::from(found.is_some());
            }
            let (low, high) = (from.min(from + (to - from) * 0.2), from.max(from + (to - from) * 0.2));
            let touches = |it: &usize| {
                let (a, b) = made.bounds(*it);
                !made.is_away(*it) && a.cmple(high).all() && b.cmpge(low).all()
            };
            let mut near = Vec::new();
            made.near(low, high, &|_| false, |it| near.push(it));
            near.sort_unstable();
            assert_eq!(near, (0..made.len()).filter(touches).collect::<Vec<_>>(), "{when}: each of them, and only once");
            let moving: Vec<_> = made.moving(low, high).collect();
            assert_eq!(moving, near.iter().copied().filter(|it| made.moves(*it)).collect::<Vec<_>>(), "{when}");
            let (mut still, mut wants) = (0, 0);
            made.still(low, high, |_| still += 1);
            near.iter().filter(|it| !made.moves(**it)).for_each(|it| made.of(*it, &made.place(*it), low, high, &mut |_| wants += 1));
            assert_eq!(still, wants, "{when}");
        }
        assert!(hits > 100, "{when}: only {hits} of them met something");
    };
    made.ready();
    check(&made, 0, "at rest");
    // Each of them twice, and still once on the list.
    (0..40).chain(0..40).for_each(|it| made.shift(it * 7, somewhere()));
    check(&made, 40, "shifted");
    (0..90).for_each(|it| made.hide(it * 3, true));
    check(&made, 40, "hidden");
    (0..30).for_each(|it| made.hide(it * 6, false));
    stand(&mut made, 60, &mut somewhere);
    (0..10).for_each(|it| made.shift(400 + it, somewhere()));
    check(&made, 100, "with late ones");
    assert!((0..made.len()).all(|it| made.moves(it) == (it % 4 > 0)), "a shift changes nothing about what may move");
    made.ready();
    check(&made, 0, "at rest again");
}

/// Counts how often a mesh is read, and takes a while over it.
fn counting(count: &Arc<AtomicU32>, works: bool) -> Fetch {
    let count = count.clone();
    Arc::new(move |_| {
        count.fetch_add(1, Ordering::Relaxed);
        std::thread::sleep(std::time::Duration::from_millis(20));
        works.then(|| Shape::block(Vec3::ZERO, Vec3::ONE))
    })
}

fn common(count: &Arc<AtomicU32>, works: bool, file: &str, stamp: &str) -> Solids {
    let source = (PathBuf::from(file), stamp.to_owned());
    let mut made = Solids::common(counting(count, works), Arc::new(move |name| (name != "own").then(|| source.clone())));
    made.stand("post", Affine3A::IDENTITY, (Vec3::splat(-0.5), Vec3::splat(0.5)), false);
    made.ready();
    made
}

#[test]
fn places_that_are_open_together_read_a_mesh_once() {
    let count = Arc::new(AtomicU32::new(0));
    let all: Vec<Solids> = (0..8).map(|_| common(&count, true, "once", "1")).collect();
    let start = std::sync::Barrier::new(all.len());
    std::thread::scope(|scope| {
        for it in &all {
            scope.spawn(|| {
                start.wait();
                assert!(!it.clear(Vec3::X * 2.0, Vec3::X * -2.0, &|_| false));
            });
        }
    });
    assert_eq!(count.load(Ordering::Relaxed), 1);
    // The file is another one now, and whoever is there already keeps what he has.
    let edited = common(&count, true, "once", "2");
    assert!(!edited.is_here(0) && all[0].is_here(0));
    edited.fetch(Vec3::ZERO, 1.0);
    assert_eq!(count.load(Ordering::Relaxed), 2);
    assert!(!Arc::ptr_eq(&edited.meshes[0].slot, &all[0].meshes[0].slot));
}

#[test]
fn a_shape_leaves_with_the_last_place_that_has_it() {
    let count = Arc::new(AtomicU32::new(0));
    let first = common(&count, true, "leaves", "1");
    first.fetch(Vec3::ZERO, 1.0);
    let slot = Arc::downgrade(&first.meshes[0].slot);
    let next = common(&count, true, "leaves", "1");
    drop(first);
    assert!(next.is_here(0) && count.load(Ordering::Relaxed) == 1);
    drop(next);
    assert!(slot.upgrade().is_none());
    // The names of what is gone do not add up either.
    let mut slots = Slots::default();
    for index in 0..5000 {
        slots.of((PathBuf::from("many"), index.to_string()));
        assert!(slots.all.len() <= 256);
    }
}

#[test]
fn what_could_not_be_read_or_has_no_source_is_nobody_elses() {
    let count = Arc::new(AtomicU32::new(0));
    let broken = common(&count, false, "broken", "1");
    broken.fetch(Vec3::ZERO, 1.0);
    let next = common(&count, true, "broken", "1");
    assert!(broken.is_here(0) && !next.is_here(0));
    next.fetch(Vec3::ZERO, 1.0);
    assert!(!next.clear(Vec3::X * 2.0, Vec3::X * -2.0, &|_| false));
    let [one, two] = [(); 2].map(|()| {
        let mut made = common(&count, true, "own", "1");
        let own = made.stand("own", Affine3A::IDENTITY, (Vec3::splat(-0.5), Vec3::splat(0.5)), true);
        made.meshes[made.pieces[own].mesh as usize].slot.clone()
    });
    assert!(!Arc::ptr_eq(&one, &two));
}

#[test]
fn parallel_tree_and_solid_cache_roundtrip_match_raycasts() {
    // Grid large enough (>16384 tris) to exercise parallel BVH build and disk cache roundtrip.
    let mut tris = Vec::with_capacity(20_000);
    for y in 0..100 {
        for x in 0..100 {
            let (x0, y0) = (x as f32 * 0.1, y as f32 * 0.1);
            let (x1, y1) = (x0 + 0.1, y0 + 0.1);
            let z = (x0 * 0.5).sin() * 0.2 + (y0 * 0.3).cos() * 0.2;
            tris.push([vec3(x0, y0, z), vec3(x1, y0, z), vec3(x1, y1, z)]);
            tris.push([vec3(x0, y0, z), vec3(x1, y1, z), vec3(x0, y1, z)]);
        }
    }
    let shape = Shape::new(tris);
    let path = std::env::temp_dir().join(format!("heaven-solid-cache-{}.heav", std::process::id()));
    save_solid_cache(&path, &shape).unwrap();
    let loaded = load_solid_cache(&path).unwrap();
    assert_eq!(loaded.nodes().len(), shape.nodes().len());
    assert_eq!(loaded.triangles().len(), shape.triangles().len());
    assert_eq!((loaded.low, loaded.high), (shape.low, shape.high));
    for (x, y) in [(1.23f32, 4.56f32), (8.88, 2.11), (0.05, 9.95)] {
        let from = vec3(x, y, 2.0);
        let to = vec3(x, y, -2.0);
        let mut m1 = 1.0f32;
        let mut m2 = 1.0f32;
        let way = to - from;
        let t1 = shape.triangles();
        shape.along(from, way, &mut m1, |i, most| {
            if let Some(hit) = meets(from, way, &t1[i])
                && hit < *most
            {
                *most = hit;
            }
        });
        let t2 = loaded.triangles();
        loaded.along(from, way, &mut m2, |i, most| {
            if let Some(hit) = meets(from, way, &t2[i])
                && hit < *most
            {
                *most = hit;
            }
        });
        assert!(m1 < 1.0 && (m1 - m2).abs() < 1e-6, "{m1} vs {m2}");
    }
    let _ = std::fs::remove_file(&path);
}

#[test]
fn fingerprint_changes_when_generated_box_dimensions_change() {
    let fetch: Fetch = Arc::new(|_| None);
    let rot = Affine3A::from_rotation_z(std::f32::consts::FRAC_PI_4);
    let mut a = Solids::new(Arc::clone(&fetch));
    a.stand("box#0", rot, (vec3(-1.0, -0.5, -0.5), vec3(1.0, 0.5, 0.5)), false);
    let mut b = Solids::new(fetch);
    b.stand("box#0", rot, (vec3(-0.5, -1.0, -0.5), vec3(0.5, 1.0, 0.5)), false);
    assert_ne!(a.fingerprint(), b.fingerprint());
}

#[test]
fn parallel_rayon_workers_contending_on_same_large_mesh_never_deadlock() {
    use rayon::prelude::*;

    let mut tris = Vec::with_capacity(20_000);
    for y in 0..100 {
        for x in 0..100 {
            let (x0, y0) = (x as f32 * 0.1, y as f32 * 0.1);
            let (x1, y1) = (x0 + 0.1, y0 + 0.1);
            tris.push([vec3(x0, y0, 0.0), vec3(x1, y0, 0.0), vec3(x1, y1, 0.0)]);
            tris.push([vec3(x0, y0, 0.0), vec3(x1, y1, 0.0), vec3(x0, y1, 0.0)]);
        }
    }
    let fetch: Fetch = Arc::new(move |_| Some(tris.clone()));
    let mut solids = Solids::new(fetch);
    solids.stand("grid", Affine3A::IDENTITY, (vec3(0.0, 0.0, -1.0), vec3(10.0, 10.0, 1.0)), false);
    solids.ready();

    let outer = rayon::ThreadPoolBuilder::new().num_threads(2).build().unwrap();
    let hits: usize = outer.install(|| {
        (0..64)
            .into_par_iter()
            .filter(|&i| {
                let x = (i % 8) as f32 + 0.5;
                let y = (i / 8) as f32 + 0.5;
                solids.ray(vec3(x, y, 2.0), vec3(x, y, -2.0), &|_| false).is_some()
            })
            .count()
    });
    assert_eq!(hits, 64);
}

#[test]
fn solid_cache_rejects_corrupt_bvh_indices() {
    let path = std::env::temp_dir().join(format!("heaven-solid-corrupt-{}.heav", std::process::id()));
    let tri = [[0.0f32, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]].map(Vec3::from_array);
    let write = |nodes: &[Node], tris: &[Triangle]| {
        let mut w = heaven_asset::blob::Writer::default();
        w.put("nodes", "u32x8", nodes);
        w.put("triangles", "f32x9", tris);
        w.save(&path, SOLID_CACHE_MAGIC, &SolidCacheHeader { low: [0.0; 3], high: [1.0; 3] }).unwrap();
    };
    // Out-of-bounds child index.
    write(&[Node { low: Vec3::ZERO, high: Vec3::ONE, first: 99, count: 0 }], &[tri]);
    assert!(load_solid_cache(&path).is_none());
    // Cyclic self-referencing internal node.
    write(&[Node { low: Vec3::ZERO, high: Vec3::ONE, first: 0, count: 0 }, Node { low: Vec3::ZERO, high: Vec3::ONE, first: 0, count: 1 }], &[tri]);
    assert!(load_solid_cache(&path).is_none());
    // Out-of-bounds leaf triangle range.
    write(&[Node { low: Vec3::ZERO, high: Vec3::ONE, first: 0, count: 5 }], &[tri]);
    assert!(load_solid_cache(&path).is_none());
    // Valid single-leaf tree loads cleanly.
    write(&[Node { low: Vec3::ZERO, high: Vec3::ONE, first: 0, count: 1 }], &[tri]);
    assert!(load_solid_cache(&path).is_some());
    let _ = std::fs::remove_file(&path);
}

#[test]
fn solid_cache_does_not_persist_when_origin_changes_before_or_during_fetch() {
    let folder = std::env::temp_dir().join(format!("heaven-solid-origin-race-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&folder);
    std::fs::create_dir_all(&folder).unwrap();
    let _cache = crate::tests::TestCacheGuard::new(folder.join("cache"));

    let mut big_tris = Vec::with_capacity(1152);
    for y in 0..24 {
        for x in 0..24 {
            let (x0, y0) = (x as f32 * 0.08 - 0.96, y as f32 * 0.08 - 0.96);
            let (x1, y1) = (x0 + 0.08, y0 + 0.08);
            big_tris.push([vec3(x0, y0, 0.0), vec3(x1, y0, 0.0), vec3(x1, y1, 0.0)]);
            big_tris.push([vec3(x0, y0, 0.0), vec3(x1, y1, 0.0), vec3(x0, y1, 0.0)]);
        }
    }

    // Case 1: Origin switches to a local override AFTER registration and BEFORE first fetch.
    let shared_src = (folder.join("shared/mesh1.heav"), "v1".to_owned());
    let local_src = (folder.join("local/mesh1.heav"), "v1".to_owned());
    let current = Arc::new(Mutex::new(shared_src.clone()));
    let cur_cb = Arc::clone(&current);
    let tris1 = big_tris.clone();
    let mut s1 = Solids::common(Arc::new(move |_| Some(tris1.clone())), Arc::new(move |_| Some(cur_cb.lock().unwrap().clone())));
    s1.stand("m1", Affine3A::IDENTITY, (Vec3::splat(-1.0), Vec3::splat(1.0)), false);
    s1.ready();
    *current.lock().unwrap() = local_src;
    assert!(s1.ray(vec3(0.0, 0.0, 2.0), vec3(0.0, 0.0, -2.0), &|_| false).is_some());
    assert!(!solid_cache_path(&shared_src).exists(), "local override geometry must never be persisted under shared cache key");

    // Case 2: Origin switches DURING fetch.
    let shared_src2 = (folder.join("shared/mesh2.heav"), "v1".to_owned());
    let local_src2 = (folder.join("local/mesh2.heav"), "v1".to_owned());
    let current2 = Arc::new(Mutex::new(shared_src2.clone()));
    let cur_cb2 = Arc::clone(&current2);
    let cur_fetch = Arc::clone(&current2);
    let tris2 = big_tris;
    let mut s2 = Solids::common(
        Arc::new(move |_| {
            *cur_fetch.lock().unwrap() = local_src2.clone();
            Some(tris2.clone())
        }),
        Arc::new(move |_| Some(cur_cb2.lock().unwrap().clone())),
    );
    s2.stand("m2", Affine3A::IDENTITY, (Vec3::splat(-1.0), Vec3::splat(1.0)), false);
    s2.ready();
    assert!(s2.ray(vec3(0.0, 0.0, 2.0), vec3(0.0, 0.0, -2.0), &|_| false).is_some());
    assert!(!solid_cache_path(&shared_src2).exists(), "in-flight override must prevent persisting under old shared cache key");

    let _ = std::fs::remove_dir_all(&folder);
}
