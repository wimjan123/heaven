//! The packs that all checkouts share have to belong to the raw files of this moment.

use std::{
    fs::File,
    path::PathBuf,
    time::{Duration, SystemTime},
};

use heaven_asset::{blob::Writer, pack, raw};
use heaven_bake::Store;

struct Home(PathBuf);

impl Home {
    fn new(name: &str) -> Self {
        let home = std::env::temp_dir().join(format!("heaven-cache-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&home).unwrap();
        Self(home)
    }

    /// One triangle with its first corner that far out, written at that time.
    fn triangle(&self, out: f32, time: SystemTime) {
        let mut file = Writer::default();
        file.put("points", "f32x3", &[[out, 0.0, 0.0], [0.0, 10.0, 0.0], [0.0, 0.0, 10.0f32]]).put("normals", "f32x3", &[[1.0, 0.0, 0.0f32]; 3]).put(
            "indices",
            "u32",
            &[0u32, 1, 2],
        );
        let path = Store::new(&self.0).raw_path("/Game/Test/Triangle");
        let header = raw::Mesh { sections: vec![raw::Section { count: 3, ..Default::default() }], ..Default::default() };
        file.save(&path, "mesh", &header).unwrap();
        File::options().write(true).open(&path).unwrap().set_modified(time).unwrap();
    }

    /// How far the baked triangle reaches.
    fn reach(&self) -> f32 {
        Store::new(&self.0).mesh("/Game/Test/Triangle").unwrap().header::<pack::Mesh>().unwrap().max[0]
    }
}

impl Drop for Home {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn two_versions_within_one_tick_of_the_clock_are_two_versions() {
    let (home, now) = (Home::new("tick"), SystemTime::now());
    home.triangle(10.0, now);
    assert!((home.reach() - 0.1).abs() < 1e-3);
    home.triangle(30.0, now + Duration::from_nanos(20));
    assert!((home.reach() - 0.3).abs() < 1e-3, "20 nanoseconds later");
    home.triangle(50.0, now + Duration::from_nanos(20));
    assert!((home.reach() - 0.5).abs() < 1e-3, "at the very same time");
}

/// Two people whose bodies have the same last name must not share what was baked for one of them.
#[test]
#[ignore = "requires reference exports under HEAVEN_TEST_EXPORTS"]
fn a_coat_lies_on_the_body_of_its_wearer() {
    let store = Store::new(&exports());
    let [a_body, b_body] = ["A", "B"].map(|name| format!("/Game/Reference/{name}/SK_Fitting"));
    let coat = store
        .raw("/Game/Reference/BP_Actor")
        .unwrap()
        .header::<raw::Person>()
        .unwrap()
        .parts
        .into_iter()
        .find(|part| part.class == "ChaosClothComponent")
        .unwrap()
        .asset;
    let [a, b] = [&a_body, &b_body].map(|body| store.cloth(&coat, body).unwrap().unwrap());
    assert!(a.points.len() == b.points.len() && a.gap != b.gap, "both got the same cage of {coat}");
}

fn exports() -> PathBuf {
    std::env::var_os("HEAVEN_TEST_EXPORTS")
        .map(PathBuf::from)
        .expect("set HEAVEN_TEST_EXPORTS to the directory containing optional reference exports under raw/")
}

#[test]
#[ignore = "requires reference exports under HEAVEN_TEST_EXPORTS"]
fn skin_gives_way_only_where_a_whole_body_wears_something() {
    let store = Store::new(&exports());
    let much = |name: &str| -> Option<Vec<u8>> {
        let person: raw::Person = store.raw(&format!("/Game/Reference/BP_{name}")).ok()?.header().unwrap();
        let of = |class: &str, name: &str| person.parts.iter().find(|it| it.class == class && (name.is_empty() || it.name == name)).unwrap().asset.clone();
        Some(store.tucked(&of("SkeletalMeshComponent", "Body"), &[(&of("ChaosClothComponent", ""), vec![])]).unwrap())
    };
    let (Some(whole_body), Some(cut_body)) = (much("Whole"), much("Cut")) else { panic!("the whole and the cut body are not among the exports") };
    let share = whole_body.iter().filter(|it| **it == 255).count() as f32 / whole_body.len() as f32;
    assert!((0.1..0.5).contains(&share), "{share} of the body lies under clothes");
    assert!(cut_body.iter().all(|it| *it == 0));
}
