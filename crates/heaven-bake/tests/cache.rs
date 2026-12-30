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

/// Eight corners around the middle, in centimetres, with their faces to the outside as Unreal has them.
fn block(half: [f32; 3], middle: [f32; 3]) -> (Vec<[f32; 3]>, Vec<u32>) {
    let points = (0..8).map(|k| std::array::from_fn(|i| middle[i] + if k >> i & 1 == 1 { half[i] } else { -half[i] })).collect();
    let sides = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [2, 6, 7, 3], [0, 4, 6, 2], [1, 3, 7, 5]];
    (points, sides.iter().flat_map(|[a, b, c, d]| [*a, *c, *b, *a, *d, *c]).collect())
}

/// A collar has a head in it, and the body that it is baked on has none.
#[test]
fn an_outfit_brings_along_what_pushes_it() {
    let home = Home::new("pushes");
    let store = Store::new(&home.0);
    let with_hands: Vec<_> = ["chest", "head", "hand_l", "hand_r"]
        .map(|name| raw::Bone { name: name.into(), parent: -1, rest: raw::Place { turn: [0.0, 0.0, 0.0, 1.0], scale: [1.0; 3], ..Default::default() } })
        .into();
    let bones: Vec<_> = [("chest", -1), ("head", 0)]
        .map(|(name, parent)| raw::Bone { name: name.into(), parent, rest: raw::Place { turn: [0.0, 0.0, 0.0, 1.0], scale: [1.0; 3], ..Default::default() } })
        .into();
    let legs = [
        "pelvis",
        "spine_02",
        "thigh_l",
        "calf_l",
        "foot_l",
        "ball_l",
        "thigh_r",
        "calf_r",
        "foot_r",
        "ball_r",
        "hand_l",
        "middle_03_l",
        "hand_r",
        "middle_03_r",
    ];
    let place = |k: usize| raw::Place { at: [k as f32 * 7.0, 0.0, 10.0], turn: [0.0, 0.0, 0.0, 1.0], scale: [1.0; 3] };
    let (skin, faces) = block([40.0; 3], [0.0, 0.0, -80.0]);
    let mut body = Writer::default();
    body.put("points", "f32x3", &skin).put("indices", "u32", &faces).put("joints", "u16x8", &[[0u16; 8]; 8]).put(
        "weights",
        "u16x8",
        &[[65535u16, 0, 0, 0, 0, 0, 0, 0]; 8],
    );
    let header = raw::Skin {
        bones: legs.iter().enumerate().map(|(k, name)| raw::Bone { name: (*name).into(), parent: -1, rest: place(k) }).collect(),
        ..Default::default()
    };
    body.save(&store.raw_path("/Game/Test/Body"), "skin", &header).unwrap();

    let cage: Vec<[f32; 3]> = (0..9).map(|k| [(k % 3) as f32 * 4.0 - 4.0, 9.0, (k / 3) as f32 * 4.0]).collect();
    let cells: Vec<u32> = [0u32, 1, 3, 4].iter().flat_map(|k| [*k, k + 1, k + 4, *k, k + 4, k + 3]).collect();
    let (head, around) = block([5.0, 8.0, 6.0], [0.0, 0.0, 10.0]);
    let one = [1.0f32, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
    let mut file = Writer::default();
    file.put("points", "f32x3", &cage).put("indices", "u32", &cells).put("p0_rest_points", "f32x3", &cage).put("p0_indices", "u32", &cells);
    file.put("p0_rest_normals", "f32x3", &[[0.0f32, 1.0, 0.0]; 9]).put("p0_map_MaxDistance", "f32", &[0.0f32, 0.0, 0.0, 0.5, 0.5, 0.5, 1.0, 1.0, 1.0]);
    file.put("p0_pattern", "f32x2", &[[0.0f32; 2]; 9]).put("p0_flat_points", "u32", &[0u32, 1, 2, 3, 4, 5, 6, 7, 8]);
    file.put("p0_joints", "u16x8", &[[0u16; 8]; 9]).put("p0_weights", "f32x8", &[one; 9]);
    file.put("proxy_points", "u32x4", &[[0u32, 1, 4, 0]; 9]).put("proxy_shares", "f32", &[1.0f32; 9]);
    file.put("push0_points", "f32x3", &head).put("push0_indices", "u32", &around);
    let range = |low: f32, high: f32| serde_json::json!({ "enabled": true, "low": [low], "high": [high] });
    let about = raw::Cloth {
        bones,
        patterns: vec![raw::ClothPattern { points: 9, maps: vec!["MaxDistance".into()], ..Default::default() }],
        config: serde_json::json!([{ "MaxDistance": range(0.0, 5.0), "CollisionThickness": range(0.8, 0.8) }]),
        proxies: 1,
        pushes: vec![raw::Push { joint: "head".into(), from: [0.0, 0.0, 6.0], to: [0.0, 0.0, 14.0] }],
        ..Default::default()
    };
    file.save(&store.raw_path("/Game/Test/Collar"), "cloth", &about).unwrap();

    // A line without a length has no way around it, and that has to be said and not baked.
    let short = raw::Cloth { pushes: vec![raw::Push { joint: "head".into(), ..Default::default() }], ..about.clone() };
    file.save(&store.raw_path("/Game/Test/Short"), "cloth", &short).unwrap();
    assert!(format!("{:#}", store.cloth("/Game/Test/Short", "/Game/Test/Body").unwrap_err()).contains("needs a line"));
    // A coat with trousers under it may have a collar as well.
    file.put("coat", "u8", &[1u8]).put("trousers", "f32x3", &cage).put("trouser_indices", "u32x3", &[[0u32, 1, 3]]);
    let coat = raw::Cloth { bones: with_hands, ..about.clone() };
    file.save(&store.raw_path("/Game/Test/Coat"), "cloth", &coat).unwrap();
    assert_eq!(store.cloth("/Game/Test/Coat", "/Game/Test/Body").unwrap().expect("a cage").limbs.len(), 1);

    let made = store.cloth("/Game/Test/Collar", "/Game/Test/Body").unwrap().expect("a cage");
    assert_eq!((made.limbs.len(), made.bones[made.limbs[0].joint as usize].as_str(), made.yields), (1, "head", true));
    assert!(made.gap.iter().all(|it| (it - 0.008).abs() < 1e-6), "the body below has no say: {:?}", made.gap);
    // Ahead of the middle of the head its skin is 8 cm away, and to its left 5.
    let far = |ahead: f32, left: f32| {
        let limb = &made.limbs[0];
        let looks = (0..pack::Limb::AROUND * 8).map(|k| (limb.look(7.5, k as f32 / 8.0).1, k as f32 / 8.0));
        let around = looks.max_by(|a, b| (a.0.y * ahead + a.0.x * left).abs().total_cmp(&(b.0.y * ahead + b.0.x * left).abs())).unwrap().1;
        limb.radius[7 * pack::Limb::AROUND + around.round() as usize % pack::Limb::AROUND]
    };
    assert!((far(1.0, 0.0) - 0.08).abs() < 0.012 && (far(0.0, 1.0) - 0.05).abs() < 0.012, "{} and {}", far(1.0, 0.0), far(0.0, 1.0));
}
