//! The hair of a real person through the store, on a computer that has the raw exports.

use std::path::PathBuf;

use heaven_asset::{
    blob::{Blobs, Writer},
    raw, trail,
};
use heaven_bake::{Hangs, STAMPS, Store, Wearer};

/// What a pack step lays in a folder after listening: the baked files, and of the raw ones only the header.
fn packed(heard: &trail::Trail, home: &std::path::Path, to: &std::path::Path) {
    for from in &heard.files {
        let Ok(name) = from.strip_prefix(home) else { continue };
        std::fs::create_dir_all(to.join(name).parent().unwrap()).unwrap();
        if name.starts_with("raw") {
            let raw = Blobs::open(from).unwrap();
            Writer::default().save(&to.join(name), raw.kind(), &raw.header::<serde_json::Value>().unwrap()).unwrap();
        } else {
            std::fs::copy(from, to.join(name)).unwrap();
        }
    }
    std::fs::write(to.join(STAMPS), serde_json::to_vec(&heard.stamps).unwrap()).unwrap();
}

#[test]
#[ignore = "requires reference character exports under HEAVEN_TEST_EXPORTS"]
fn a_person_keeps_her_hair_also_in_a_packed_game() {
    let home = std::env::var_os("HEAVEN_TEST_EXPORTS")
        .map(PathBuf::from)
        .expect("set HEAVEN_TEST_EXPORTS to the directory containing optional reference exports under raw/");
    let own = std::env::temp_dir().join(format!("heaven-store-{}", std::process::id()));
    std::fs::create_dir_all(&own).unwrap();
    std::os::unix::fs::symlink(home.join("raw"), own.join("raw")).unwrap();
    let store = Store::new(&own);
    let person: raw::Person = store.raw("/Game/Reference/BP_Actor").unwrap().header().unwrap();
    let part = |name: &str| person.parts.iter().find(|part| part.name == name).unwrap();
    let wearer = Wearer { face: &part("Face").asset, body: &part("Body").asset, clothes: &[&part("Outfit").asset], thick: 0.0 };
    let style = |name: &str| Hangs { hair: &part(name).asset, socket: &part(name).socket, place: part(name).place, from: "", off: false };
    let styles = [style("wine"), style("Eyebrows")];
    trail::listen();
    let first = store.hair_on(&wearer, &styles).unwrap();
    let to = own.join("packed");
    packed(&trail::heard(), &own, &to);
    let there = Store::new(&to).hair_on(&wearer, &styles).expect("a packed game has her hair");
    assert!(there.iter().zip(&first).all(|(a, b)| a.0 == b.0 && a.1.strands == b.1.strands), "it is the same hair there");
    let start = std::time::Instant::now();
    let again = store.hair_on(&wearer, &styles).unwrap();
    assert!(start.elapsed().as_secs_f32() < 1.0, "the second time it comes from the disk");
    std::fs::remove_dir_all(&own).unwrap();
    assert!(first[0].0 == again[0].0 && first[0].0 != first[1].0, "the same hair keeps its name");
    let [first, again] = [first, again].map(|all| all.into_iter().map(|it| it.1).collect::<Vec<_>>());
    for (a, b) in first.iter().zip(&again) {
        assert!(a.strands == b.strands && a.guides.points == b.guides.points);
    }
    assert!(first[1].strands.iter().all(|strand| strand.triangle != u32::MAX), "every hair of a brow has skin under it");
    assert!(first[0].strands.iter().filter(|strand| strand.triangle == u32::MAX).count() * 10 > first[0].strands.len() * 9, "long hair hangs from the head");
    assert!(!first[0].guides.points.is_empty() && first[1].guides.points.is_empty(), "long hair swings and brows do not");
}
