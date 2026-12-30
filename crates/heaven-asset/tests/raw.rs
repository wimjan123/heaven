//! Reads one file of each kind from raw Unreal exports, through the types of the contract.

use std::{collections::BTreeMap, path::PathBuf};

use heaven_asset::{blob::Blobs, raw};

fn folder() -> PathBuf {
    let folder = PathBuf::from(std::env::var_os("HEAVEN_TEST_EXPORTS").expect("set HEAVEN_TEST_EXPORTS to the folder with the reference exports under raw/"))
        .join("raw");
    assert!(folder.is_dir(), "{} is not there", folder.display());
    folder
}

fn files(folder: PathBuf) -> Vec<PathBuf> {
    let (mut open, mut found) = (vec![folder], vec![]);
    while let Some(next) = open.pop() {
        for entry in std::fs::read_dir(next).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                open.push(path);
            } else if path.extension().is_some_and(|end| end == "heav") && !entry.file_name().to_string_lossy().starts_with('.') {
                found.push(path);
            }
        }
    }
    found.sort();
    found
}

#[test]
#[ignore = "requires external exports under HEAVEN_TEST_EXPORTS"]
fn one_file_of_each_kind_reads_as_the_contract_says() {
    let mut seen = BTreeMap::<String, PathBuf>::new();
    for path in files(folder()) {
        let file = Blobs::open(&path).unwrap();
        // The largest says the most.
        let old = seen.entry(file.kind().into()).or_insert_with(|| path.clone());
        if std::fs::metadata(&path).unwrap().len() > std::fs::metadata(&*old).unwrap().len() {
            *old = path;
        }
    }
    assert!(!seen.is_empty(), "no .heav files among the exports");
    for (kind, path) in &seen {
        let file = Blobs::open(path).unwrap();
        let origin: raw::Origin = file.header().unwrap();
        // Raw exports carry a stamp, and generated assets record their provenance in `made`.
        let made: serde_json::Value = file.header().unwrap();
        assert!((!origin.stamp.is_empty() || made["made"].is_string()) && !origin.source.is_empty(), "{}", path.display());
        let points = |name: &str| file.get::<[f32; 3]>(name).unwrap().len();
        match kind.as_str() {
            "mesh" => {
                let head: raw::Mesh = file.header().unwrap();
                assert_eq!(file.get::<u32>("indices").unwrap().len(), head.sections.iter().map(|part| part.count as usize).sum::<usize>());
                assert_eq!(points("points"), points("normals"));
                assert_eq!(points("points"), file.get::<[f32; 4]>("tangents").unwrap().len());
            }
            "skin" => {
                let head: raw::Skin = file.header().unwrap();
                assert!(head.bones.len() > 1 && head.influences > 0);
                assert_eq!(file.bytes("weights").unwrap().len(), points("points") * head.influences as usize * 2);
            }
            "skeleton" => assert!(!file.header::<raw::Skeleton>().unwrap().bones.is_empty()),
            "texture" => {
                let head: raw::Texture = file.header().unwrap();
                assert!(head.width <= 4096 && head.height > 0 && !file.bytes("texels").unwrap().is_empty());
            }
            "material" => assert!(!file.header::<raw::Material>().unwrap().parents.is_empty()),
            "graph" => {
                let head: raw::Graph = file.header().unwrap();
                assert!(head.nodes.iter().flat_map(|node| &node.inputs).chain(&head.outputs).all(|wire| wire.node < head.nodes.len() as i32));
            }
            "hair" => {
                let head: raw::Hair = file.header().unwrap();
                assert_eq!(file.get::<u32>("g0_first").unwrap().len(), head.groups[0].curves as usize + 1);
                assert_eq!(file.get::<f32>("g0_radius").unwrap().len(), points("g0_points"));
            }
            "cloth" => {
                let head: raw::Cloth = file.header().unwrap();
                assert_eq!(head.config.as_array().unwrap().len(), head.patterns.len());
                for (number, pattern) in head.patterns.iter().enumerate() {
                    assert_eq!(points(&format!("p{number}_rest_points")), pattern.points as usize);
                }
            }
            "clip" => {
                let head: raw::Clip = file.header().unwrap();
                assert_eq!(file.get::<f32>("curves").unwrap().len(), head.frames as usize * head.curves.len());
                assert_eq!(file.get::<[f32; 4]>("turns").unwrap().len(), head.frames as usize * head.bones.len());
            }
            // The wardrobe library, which the engine learns to read with the library itself. Its files are in the shared folder already.
            "piece" | "skin of all" => {}
            "person" => assert!(file.header::<raw::Person>().unwrap().parts.iter().any(|part| part.class == "SkeletalMeshComponent")),
            "place" => assert!(!file.header::<raw::Map>().unwrap().parts.is_empty()),
            "sound" => assert!(file.header::<raw::Sound>().unwrap().rate > 0),
            "object" => assert!(!file.header::<raw::Object>().unwrap().class.is_empty()),
            other => panic!("{other} is not in the contract ({})", path.display()),
        }
    }
}
