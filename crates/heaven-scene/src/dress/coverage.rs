//! Check the files that actually reach the renderer, including the heels and the part of the neck that belongs to the face.
use super::*;
use heaven_bake::wear::{Near, ways};
use rayon::prelude::*;

fn exposed(store: &Store, body: &str, face: &str, files: &[String]) -> Result<Vec<Vec3>> {
    let cloth = files
        .iter()
        .map(|name| {
            let file = store.raw(name)?;
            let points: Vec<_> = file.get::<[f32; 3]>("points")?.iter().map(|p| axes::point(*p)).collect();
            let triangles = file.get::<u32>("indices")?.as_chunks::<3>().0;
            Ok(Near::new(&points, &ways(&points, triangles), triangles))
        })
        .collect::<Result<Vec<_>>>()?;
    let mask = store.raw(&files[0])?;
    let mut skin = store.skin_under(body, face, &[])?;
    if mask.has("foot") {
        for (i, p) in mask.get::<u32>("foot")?.iter().zip(mask.get::<Vec3>("foot_at")?) {
            skin.points[*i as usize] = *p;
        }
    }
    let whole = Near::new(&skin.points, &skin.normals, &skin.triangles);
    let face = store.raw(face)?;
    let head = face.get::<[f32; 3]>("points")?;
    let mut samples: Vec<_> = mask.get::<u32>("covers_face")?.iter().map(|i| axes::point(head[*i as usize])).collect();
    let body = store.raw(body)?;
    let mut points: Vec<_> = body.get::<[f32; 3]>("points")?.iter().map(|p| axes::point(*p)).collect();
    if mask.has("foot_raw") {
        for (i, p) in mask.get::<u32>("foot_raw")?.iter().zip(mask.get::<[f32; 3]>("foot_raw_at")?) {
            points[*i as usize] = axes::point(*p);
        }
    }
    let mut cut = vec![false; points.len()];
    for i in mask.get::<u32>("covers")? {
        cut[*i as usize] = true;
    }
    for t in body.get::<u32>("indices")?.as_chunks::<3>().0.iter().filter(|t| t.iter().all(|i| cut[*i as usize])) {
        let [a, b, c] = t.map(|i| points[i as usize]);
        samples.push((a + b + c) / 3.0);
    }
    // A view through the opening must hit the original skin first. Allow cloth touching it to within 2 mm.
    Ok(samples
        .into_iter()
        .filter(|at| {
            [Vec3::NEG_Y, Vec3::X, Vec3::NEG_X, Vec3::Y]
                .into_iter()
                .any(|eye| !cloth.iter().any(|it| it.blocks(*at, eye, -0.002, 2.0)) && !whole.blocks(*at, eye, 1e-5, 2.0))
        })
        .collect())
}

/// The pieces of the library in so many parts, so that several machines share them.
fn no_holes(part: usize, parts: usize) -> Result<()> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../..");
    let store = Store::new(&heaven_asset::home()).with_own(&root.join("Saved/Heaven"));
    if !store.raw_path("/Game/Pieces/Skin").exists() {
        return Ok(());
    }
    let dresser = Dresser::new(&root.join("BuildData"));
    let fitting = dresser.read("Garments", "Fitting")?;
    let rules = dresser.rules()?;
    let mut bad = Vec::new();
    for name in dresser.library().into_iter().skip(part).step_by(parts) {
        let data = dresser.read("Pieces", &name)?;
        let kind = data["wear"]["as"].as_str().context("missing kind")?;
        let mut outfit = vec![name.clone()];
        outfit.extend(words(&fitting["shown"][kind]).into_iter().filter(|n| *n != name));
        let mut wears = outfit.iter().map(|n| Ok(dresser.piece(&rules, n)?.wears(&rules))).collect::<Result<Vec<_>>>()?;
        wears.sort_by_key(|it| it.layer);
        let one = |who: &String| -> Result<_> {
            let (body, face) = dresser.meshes(&store, who)?;
            let files = store.worn(who, &body, &face, &wears)?;
            let holes = exposed(&store, &body, &face, &files)?;
            Ok(holes.first().map(|at| format!("{who} in {name}, {} at {at:.4}", holes.len())))
        };
        let results = words(&fitting["sizes"]).par_iter().map(one).collect::<Result<Vec<_>>>()?;
        bad.extend(results.into_iter().flatten());
    }
    ensure!(bad.is_empty(), "visible skin was cut\n{}", bad.join("\n"));
    Ok(())
}

mod no_holes_in_the_skin_in_fitting_pictures {
    macro_rules! parts {
        ($parts:literal: $($name:ident $part:literal),*) => {
            $(#[test]
            fn $name() -> anyhow::Result<()> {
                super::no_holes($part, $parts)
            })*
        };
    }
    parts!(8: part_0 0, part_1 1, part_2 2, part_3 3, part_4 4, part_5 5, part_6 6, part_7 7);
}
