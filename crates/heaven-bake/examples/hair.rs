//! Bakes hairstyles and reports strand counts and size: `cargo run -p heaven-bake --example hair -- /Game/Hair/Example/G_base`

#![forbid(unsafe_code)]

fn main() -> anyhow::Result<()> {
    let store = heaven_bake::Store::new(&heaven_asset::home());
    for name in std::env::args().skip(1) {
        let start = std::time::Instant::now();
        let hair = store.hair(&name)?;
        println!(
            "{name}: {} strands, {:.1} points each, {:.1} MB, {:.2} s",
            hair.strands.len(),
            hair.points.len() as f32 / hair.strands.len() as f32,
            hair.drawn_bytes() as f32 / 1e6,
            start.elapsed().as_secs_f32()
        );
    }
    Ok(())
}
