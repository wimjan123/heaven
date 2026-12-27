//! Measure baked block memory and triangle counts for a map: `cargo run --release -p heaven-bake --example weigh -- /Game/Level/Map`.

#![forbid(unsafe_code)]

use std::{collections::BTreeSet, time::Instant};

use heaven_asset::{pack, raw};
use heaven_bake::Store;
use rayon::prelude::*;

fn main() -> anyhow::Result<()> {
    let store = Store::new(&heaven_asset::home());
    let map: raw::Map = store.raw(&std::env::args().nth(1).expect("a map"))?.header()?;
    let meshes: BTreeSet<String> = map.parts.iter().filter(|it| it.class.contains("StaticMesh") && !it.asset.is_empty()).map(|it| it.asset.clone()).collect();
    let start = Instant::now();
    let rows: Vec<_> = meshes
        .par_iter()
        .filter_map(|name| store.blocks(name).map_err(|error| eprintln!("{error:#}")).ok().and_then(|it| Some((name, it.header::<pack::Blocks>().ok()?))))
        .collect();
    println!("{} meshes in {:.1} s", rows.len(), start.elapsed().as_secs_f32());
    let blocks: Vec<&pack::Block> = rows.iter().flat_map(|it| &it.1.blocks).collect();
    let weigh = |rows: &pack::Rows| {
        rows.points as usize * 20 + rows.clusters as usize * 32 + rows.groups as usize * 20 + rows.refs as usize * 2 + rows.triangles as usize * 4
    };
    println!("{} blocks", blocks.len());
    for level in 0..12 {
        let some = blocks.iter().filter_map(|it| it.levels.get(level).or(it.levels.last()));
        let (mut bytes, mut triangles, mut errors) = (0, 0, vec![]);
        for it in some {
            bytes += weigh(&it.rows);
            triangles += it.rows.triangles;
            errors.push(it.error);
        }
        errors.sort_by(f32::total_cmp);
        println!("level {level}: {} MB, {triangles} triangles, error {:.4} median {:.4} most", bytes >> 20, errors[errors.len() / 2], errors[errors.len() - 1]);
    }
    for error in [0.0f32, 0.002, 0.008, 0.03, 0.12, 0.5, 2.0] {
        let count: u32 =
            blocks.iter().map(|it| it.cuts.iter().rfind(|cut| cut.error <= error).map_or(0, |cut| cut.parts.iter().map(|it| it[1]).sum::<u32>()) / 3).sum();
        println!("rays at {error}: {count} triangles");
    }
    Ok(())
}
