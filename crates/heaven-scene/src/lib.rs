//! Says what stands where at a second of a scene, and brings the files for it to the card.

pub mod air;
pub mod atlas;
pub mod basics;
mod before;
mod body;
mod cast;
mod change;
pub mod climate;
mod collar;
pub mod companion;
mod cushions;
pub mod dress;
pub mod gait;
pub mod ground;
pub mod hours;
mod library;
mod lips;
mod location;
pub mod mood;
mod own;
mod owned;
pub mod performed;
mod pieces;
pub mod place;
pub mod plan;
mod prints;
pub mod shelter;
mod snow;
pub mod solid;
mod stage;
pub mod studio;
mod surface;
pub mod tracks;
mod weather;

pub use atlas::{Atlas, Lies};
pub use body::Body;
pub use cast::Cast;
pub use change::Change;
pub use climate::Climate;
pub use companion::Reacts;
pub use dress::{Dresser, Wish};
pub use gait::Gait;
pub use ground::Ground;
/// Somebody whom a vehicle carries.
pub use heaven_anim::{
    Fingers, Place as Stands, Watched,
    grasp::Shape as FingerShape,
    mount::{Fist, Holds, Mount},
};
/// The player who walks himself, for the body that goes with him.
pub use heaven_anim::{
    own::{Beat, Goes},
    walk::{Air, Haul},
};
pub use heaven_asset::wrinkles;
/// Where files lie, for whoever only reads them.
pub use heaven_bake::{Store, Translate, plain};
/// Everybody's bones and clips.
pub use heaven_clip::People;
pub use library::{Grown, Library, Person, Worn, own};
pub use mood::{Mood, Moods};
pub use owned::Uses;
pub use performed::{Acted, Performed};
pub use prints::Gives;
pub use shelter::Shelter;
pub use stage::{Around, Carry, Stage};
pub use studio::Studio;

/// Whether on-disk derived scene caches (prints, cushions, solid BVHs) may be read and written.
/// Disabled in packed builds, while `trail` is collecting packaging dependencies, while `live`
/// hot-reload is tracking opened files, or when explicitly opted out via `HEAVEN_NO_SCENE_CACHE`.
pub(crate) fn derived_cache_enabled() -> bool {
    heaven_asset::packed().is_none() && !heaven_asset::trail::is_on() && !heaven_asset::live::is_on() && std::env::var_os("HEAVEN_NO_SCENE_CACHE").is_none()
}

#[cfg(test)]
thread_local! {
    static TEST_CACHE_ROOT: std::cell::RefCell<Option<std::path::PathBuf>> = const { std::cell::RefCell::new(None) };
}

pub(crate) fn derived_cache_root() -> std::path::PathBuf {
    #[cfg(test)]
    if let Some(root) = TEST_CACHE_ROOT.with(|cell| cell.borrow().clone()) {
        return root;
    }
    heaven_asset::home().join("cache")
}

pub(crate) fn prune_derived_cache() {
    let _ = heaven_asset::disk_cache::prune(&derived_cache_root(), heaven_asset::disk_cache::MAX_BYTES);
}

#[cfg(test)]
pub(crate) mod tests {
    use std::path::PathBuf;
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    use glam::{Affine3A, Vec3, vec3};
    use heaven_asset::trail;

    use crate::{Gives, Ground, cushions::Cushions, plan::Plan, prints::Prints, solid::Solids};

    pub(crate) struct TestCacheGuard(Option<PathBuf>);

    impl TestCacheGuard {
        pub(crate) fn new(dir: PathBuf) -> Self {
            let prev = super::TEST_CACHE_ROOT.with(|cell| cell.borrow_mut().replace(dir));
            Self(prev)
        }
    }

    impl Drop for TestCacheGuard {
        fn drop(&mut self) {
            let prev = self.0.take();
            super::TEST_CACHE_ROOT.with(|cell| *cell.borrow_mut() = prev);
        }
    }

    struct TrailGuard;
    impl Drop for TrailGuard {
        fn drop(&mut self) {
            let _ = trail::heard();
        }
    }

    #[test]
    fn warm_derived_caches_do_not_skip_dependencies_while_trail_listens() {
        let folder = std::env::temp_dir().join(format!("heaven-cache-trail-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let _cache = TestCacheGuard::new(folder.join("cache"));
        let prop_rows: Vec<f32> = (0..3).flat_map(|_| [0.0f32, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0]).collect();
        std::fs::write(folder.join("Seat.bin"), prop_rows.iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<_>>()).unwrap();
        std::fs::write(folder.join("Cushions.json"), r#"{"Seat": {"up": [0, 0, 1], "deepest": 0.08}}"#).unwrap();
        let plan_json = serde_json::json!({
            "scene": "Lane", "key": "trail-test", "fps": 30, "frames": 2, "place": "Lane", "origin": [0, 0, 0], "yaw": 0,
            "beats": [], "cast": [], "sounds": [], "lamps": [],
            "props": [{"name": "Seat_0", "mesh": "/Game/Lane/Meshes/Seat", "material": "", "size": [1, 1, 1], "file": "Seat.bin", "frames": 3}]
        });
        std::fs::write(folder.join("plan.json"), plan_json.to_string()).unwrap();
        let plan = Plan::open(&folder.join("plan.json"), |_| anyhow::bail!("nobody speaks")).unwrap();

        let flat = |_: &str| Some(vec![[vec3(-2.0, -2.0, 0.0), vec3(2.0, -2.0, 0.0), vec3(0.0, 2.0, 0.0)]]);
        let mut solids = Solids::new(Arc::new(flat));
        solids.stand("/Game/Lane/Meshes/Road", Affine3A::IDENTITY, (Vec3::splat(-2.0), Vec3::splat(2.0)), false);
        solids.ready();
        let ground = Ground { name: "Lane".into(), solids, controls: Vec::new(), loose: Vec::new(), arranged: Vec::new(), start: None };
        let gives = [Gives { ground: "packed_snow".into(), on: vec!["Road".into()], fixed: false, sinks: 0.01, deepest: 0.02, runners: 0.0 }];
        let sig = 0x51A7_u64 ^ u64::from(std::process::id());

        let seat_tris =
            vec![[vec3(-0.3, -0.3, 0.0), vec3(0.3, -0.3, 0.0), vec3(0.3, 0.3, 0.0)], [vec3(-0.3, -0.3, 0.0), vec3(0.3, 0.3, 0.0), vec3(-0.3, 0.3, 0.0)]];
        let mut big_tris = Vec::with_capacity(1152);
        for y in 0..24 {
            for x in 0..24 {
                let (x0, y0) = (x as f32 * 0.08 - 0.96, y as f32 * 0.08 - 0.96);
                let (x1, y1) = (x0 + 0.08, y0 + 0.08);
                big_tris.push([vec3(x0, y0, 0.0), vec3(x1, y0, 0.0), vec3(x1, y1, 0.0)]);
                big_tris.push([vec3(x0, y0, 0.0), vec3(x1, y1, 0.0), vec3(x0, y1, 0.0)]);
            }
        }
        let src = (folder.join("grid.heav"), "v1".to_owned());
        let seat_origin = (folder.join("seat.heav"), "v1".to_owned());

        // 1. Cold run with trail off warms Prints, Cushions, and Solids disk caches.
        let print_calls = AtomicUsize::new(0);
        let cushion_calls = AtomicUsize::new(0);
        let solid_calls = Arc::new(AtomicUsize::new(0));
        let _ = Prints::open_shared_cached(&gives, &plan, &ground, None, Some(sig), || {
            print_calls.fetch_add(1, Ordering::Relaxed);
            (Vec::new(), true)
        })
        .unwrap();
        let _ = Cushions::open_cached(
            &folder,
            &plan,
            || {
                cushion_calls.fetch_add(1, Ordering::Relaxed);
                (Vec::new(), true)
            },
            |_| Ok(seat_tris.clone()),
            Some(sig),
            |_| Some(seat_origin.clone()),
        )
        .unwrap();
        {
            let big = big_tris.clone();
            let cnt = Arc::clone(&solid_calls);
            let src_cb = src.clone();
            let mut s = Solids::common(
                Arc::new(move |_| {
                    cnt.fetch_add(1, Ordering::Relaxed);
                    Some(big.clone())
                }),
                Arc::new(move |_| Some(src_cb.clone())),
            );
            s.stand("grid", Affine3A::IDENTITY, (vec3(-1.0, -1.0, -1.0), vec3(1.0, 1.0, 1.0)), false);
            s.ready();
            assert!(s.ray(vec3(0.0, 0.0, 2.0), vec3(0.0, 0.0, -2.0), &|_| false).is_some());
        }
        assert_eq!((print_calls.load(Ordering::Relaxed), cushion_calls.load(Ordering::Relaxed), solid_calls.load(Ordering::Relaxed)), (1, 1, 1));

        // 2. Warm run with trail off hits all three disk caches (zero callback invocations).
        let _ = Prints::open_shared_cached(&gives, &plan, &ground, None, Some(sig), || {
            print_calls.fetch_add(1, Ordering::Relaxed);
            (Vec::new(), true)
        })
        .unwrap();
        let _ = Cushions::open_cached(
            &folder,
            &plan,
            || {
                cushion_calls.fetch_add(1, Ordering::Relaxed);
                (Vec::new(), true)
            },
            |_| Ok(seat_tris.clone()),
            Some(sig),
            |_| Some(seat_origin.clone()),
        )
        .unwrap();
        {
            let big = big_tris.clone();
            let cnt = Arc::clone(&solid_calls);
            let src_cb = src.clone();
            let mut s = Solids::common(
                Arc::new(move |_| {
                    cnt.fetch_add(1, Ordering::Relaxed);
                    Some(big.clone())
                }),
                Arc::new(move |_| Some(src_cb.clone())),
            );
            s.stand("grid", Affine3A::IDENTITY, (vec3(-1.0, -1.0, -1.0), vec3(1.0, 1.0, 1.0)), false);
            s.ready();
            assert!(s.ray(vec3(0.0, 0.0, 2.0), vec3(0.0, 0.0, -2.0), &|_| false).is_some());
        }
        assert_eq!((print_calls.load(Ordering::Relaxed), cushion_calls.load(Ordering::Relaxed), solid_calls.load(Ordering::Relaxed)), (1, 1, 1));

        // 3. With trail::listen() active (packaging), all three warm disk caches are bypassed and every dependency is recorded.
        trail::listen();
        let _guard = TrailGuard;
        assert!(!crate::derived_cache_enabled());
        let print_rig_dep = folder.join("print_body_rig.heav");
        let cushion_rig_dep = folder.join("cushion_body_rig.heav");
        let cushion_mesh_dep = folder.join("cushion_mesh.heav");
        let solid_mesh_dep = folder.join("solid_mesh.heav");
        let _ = Prints::open_shared_cached(&gives, &plan, &ground, None, Some(sig), || {
            print_calls.fetch_add(1, Ordering::Relaxed);
            trail::note(&print_rig_dep);
            (Vec::new(), true)
        })
        .unwrap();
        let _ = Cushions::open_cached(
            &folder,
            &plan,
            || {
                cushion_calls.fetch_add(1, Ordering::Relaxed);
                trail::note(&cushion_rig_dep);
                (Vec::new(), true)
            },
            |_| {
                trail::note(&cushion_mesh_dep);
                Ok(seat_tris.clone())
            },
            Some(sig),
            |_| Some(seat_origin.clone()),
        )
        .unwrap();
        {
            let big = big_tris.clone();
            let cnt = Arc::clone(&solid_calls);
            let src_cb = src.clone();
            let mesh_dep_cb = solid_mesh_dep.clone();
            let mut s = Solids::common(
                Arc::new(move |_| {
                    cnt.fetch_add(1, Ordering::Relaxed);
                    trail::note(&mesh_dep_cb);
                    Some(big.clone())
                }),
                Arc::new(move |_| Some(src_cb.clone())),
            );
            s.stand("grid", Affine3A::IDENTITY, (vec3(-1.0, -1.0, -1.0), vec3(1.0, 1.0, 1.0)), false);
            s.ready();
            assert!(s.ray(vec3(0.0, 0.0, 2.0), vec3(0.0, 0.0, -2.0), &|_| false).is_some());
        }
        assert_eq!((print_calls.load(Ordering::Relaxed), cushion_calls.load(Ordering::Relaxed), solid_calls.load(Ordering::Relaxed)), (2, 2, 2));

        let heard = trail::heard();
        assert!(heard.files.contains(&print_rig_dep), "packaging trail must collect prints/rig dependency even with warm cache");
        assert!(heard.files.contains(&cushion_rig_dep), "packaging trail must collect cushions/rig dependency even with warm cache");
        assert!(heard.files.contains(&cushion_mesh_dep), "packaging trail must collect cushions/mesh dependency even with warm cache");
        assert!(heard.files.contains(&solid_mesh_dep), "packaging trail must collect solid mesh dependency even with warm cache");

        let _ = std::fs::remove_dir_all(&folder);
    }

    #[test]
    fn prints_and_cushions_do_not_persist_when_mesh_origin_changes_or_fetch_fails() {
        use std::sync::Mutex;

        let folder = std::env::temp_dir().join(format!("heaven-cache-origin-race-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let _cache = TestCacheGuard::new(folder.join("cache"));

        let prop_rows: Vec<f32> = (0..3).flat_map(|_| [0.0f32, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0]).collect();
        std::fs::write(folder.join("Seat.bin"), prop_rows.iter().flat_map(|f| f.to_le_bytes()).collect::<Vec<_>>()).unwrap();
        std::fs::write(folder.join("Cushions.json"), r#"{"Seat": {"up": [0, 0, 1], "deepest": 0.08}}"#).unwrap();
        let plan_json = serde_json::json!({
            "scene": "Lane", "key": "origin-race", "fps": 30, "frames": 2, "place": "Lane", "origin": [0, 0, 0], "yaw": 0,
            "beats": [], "cast": [], "sounds": [], "lamps": [],
            "props": [{"name": "Seat_0", "mesh": "/Game/Lane/Meshes/Seat", "material": "", "size": [1, 1, 1], "file": "Seat.bin", "frames": 3}]
        });
        std::fs::write(folder.join("plan.json"), plan_json.to_string()).unwrap();
        let plan = Plan::open(&folder.join("plan.json"), |_| anyhow::bail!("nobody speaks")).unwrap();
        let gives = [Gives { ground: "packed_snow".into(), on: vec!["Road".into()], fixed: false, sinks: 0.01, deepest: 0.02, runners: 0.0 }];
        let sig = 0xBADC_0FFE_u64;

        // 1a. Prints: solid origin switches to a local override AFTER cache key computation (during build)
        // -> cache_stable() is true at entry, false before save_prints_cache -> must NOT persist.
        let shared_road = (folder.join("shared/road.heav"), "v1".to_owned());
        let local_road = (folder.join("local/road.heav"), "v1".to_owned());
        let cur_road = Arc::new(Mutex::new(shared_road.clone()));
        let cur_origin = Arc::clone(&cur_road);
        let cur_fetch = Arc::clone(&cur_road);
        let local_road_cb = local_road.clone();
        let mut s_override = Solids::common(
            Arc::new(move |_| {
                *cur_fetch.lock().unwrap() = local_road_cb.clone();
                Some(vec![[vec3(-2.0, -2.0, 0.0), vec3(2.0, -2.0, 0.0), vec3(0.0, 2.0, 0.0)]])
            }),
            Arc::new(move |_| Some(cur_origin.lock().unwrap().clone())),
        );
        s_override.stand("/Game/Lane/Meshes/Road", Affine3A::IDENTITY, (Vec3::splat(-2.0), Vec3::splat(2.0)), false);
        s_override.ready();
        assert!(s_override.cache_stable());
        let g_override = Ground { name: "Lane".into(), solids: s_override, controls: Vec::new(), loose: Vec::new(), arranged: Vec::new(), start: None };
        let _ = Prints::open_shared_cached(&gives, &plan, &g_override, None, Some(sig), || {
            // Simulate lazy solid fetch observing an override mid-Prints::build.
            assert!(g_override.solids.ray(vec3(0.0, 0.0, 1.0), vec3(0.0, 0.0, -1.0), &|_| false).is_some());
            (Vec::new(), true)
        })
        .unwrap();
        assert!(!g_override.solids.cache_stable());
        assert!(!folder.join("cache/prints").exists() || std::fs::read_dir(folder.join("cache/prints")).unwrap().next().is_none());

        // 1b. Also when solid fetch fails (returns None) mid-build -> must NOT persist prints cache.
        let shared_road2 = (folder.join("shared/road2.heav"), "v1".to_owned());
        let sr2 = shared_road2.clone();
        let mut s_fail = Solids::common(Arc::new(|_| None), Arc::new(move |_| Some(sr2.clone())));
        s_fail.stand("/Game/Lane/Meshes/Road", Affine3A::IDENTITY, (Vec3::splat(-2.0), Vec3::splat(2.0)), false);
        s_fail.ready();
        assert!(s_fail.cache_stable());
        let g_fail = Ground { name: "Lane".into(), solids: s_fail, controls: Vec::new(), loose: Vec::new(), arranged: Vec::new(), start: None };
        let _ = Prints::open_shared_cached(&gives, &plan, &g_fail, None, Some(sig), || {
            let _ = g_fail.solids.ray(vec3(0.0, 0.0, 1.0), vec3(0.0, 0.0, -1.0), &|_| false);
            (Vec::new(), true)
        })
        .unwrap();
        assert!(!g_fail.solids.cache_stable());
        assert!(!folder.join("cache/prints").exists() || std::fs::read_dir(folder.join("cache/prints")).unwrap().next().is_none());

        // 1c. Also when body rig construction fails or rig origins change (`cacheable == false`) -> must NOT persist prints cache.
        let sr3 = (folder.join("shared/road3.heav"), "v1".to_owned());
        let sr3_cb = sr3.clone();
        let mut s_ok = Solids::common(
            Arc::new(|_| Some(vec![[vec3(-2.0, -2.0, 0.0), vec3(2.0, -2.0, 0.0), vec3(0.0, 2.0, 0.0)]])),
            Arc::new(move |_| Some(sr3_cb.clone())),
        );
        s_ok.stand("/Game/Lane/Meshes/Road", Affine3A::IDENTITY, (Vec3::splat(-2.0), Vec3::splat(2.0)), false);
        s_ok.ready();
        let g_ok = Ground { name: "Lane".into(), solids: s_ok, controls: Vec::new(), loose: Vec::new(), arranged: Vec::new(), start: None };
        let _ = Prints::open_shared_cached(&gives, &plan, &g_ok, None, Some(sig), || (Vec::new(), false)).unwrap();
        assert!(!folder.join("cache/prints").exists() || std::fs::read_dir(folder.join("cache/prints")).unwrap().next().is_none());

        // 2. Cushions: mesh origin switches to a local override during triangle fetch -> must NOT persist under shared key.
        let shared_seat = (folder.join("shared/seat.heav"), "v1".to_owned());
        let local_seat = (folder.join("local/seat.heav"), "v1".to_owned());
        let seat_tris =
            vec![[vec3(-0.3, -0.3, 0.0), vec3(0.3, -0.3, 0.0), vec3(0.3, 0.3, 0.0)], [vec3(-0.3, -0.3, 0.0), vec3(0.3, 0.3, 0.0), vec3(-0.3, 0.3, 0.0)]];
        let cur_seat = Arc::new(Mutex::new(shared_seat.clone()));
        let _ = Cushions::open_cached(
            &folder,
            &plan,
            || (Vec::new(), true),
            |_| {
                *cur_seat.lock().unwrap() = local_seat.clone();
                Ok(seat_tris.clone())
            },
            Some(sig),
            |_| Some(cur_seat.lock().unwrap().clone()),
        )
        .unwrap();
        assert!(!folder.join("cache/cushions").exists() || std::fs::read_dir(folder.join("cache/cushions")).unwrap().next().is_none());

        // 2b. Cushions: body rig construction fails or rig origins change (`cacheable == false`) -> must NOT persist.
        let _ = Cushions::open_cached(&folder, &plan, || (Vec::new(), false), |_| Ok(seat_tris.clone()), Some(sig), |_| Some(shared_seat.clone())).unwrap();
        assert!(!folder.join("cache/cushions").exists() || std::fs::read_dir(folder.join("cache/cushions")).unwrap().next().is_none());

        // Subsequent run once shared origin is restored and rigs build cleanly must NOT hit a poisoned cache; it computes and persists cleanly.
        let calls = AtomicUsize::new(0);
        let _ = Cushions::open_cached(
            &folder,
            &plan,
            || {
                calls.fetch_add(1, Ordering::Relaxed);
                (Vec::new(), true)
            },
            |_| Ok(seat_tris.clone()),
            Some(sig),
            |_| Some(shared_seat.clone()),
        )
        .unwrap();
        assert_eq!(calls.load(Ordering::Relaxed), 1);

        let _ = std::fs::remove_dir_all(&folder);
    }
}
