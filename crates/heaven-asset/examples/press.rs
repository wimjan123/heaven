//! `press FROM TO [LEVEL]`: how much smaller the engine files of a folder get, and how long reading them takes.

use std::{
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
    time::Instant,
};

use anyhow::{Context, Result};
use heaven_asset::blob::{Blobs, press};

fn files(folder: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    for entry in std::fs::read_dir(folder)? {
        let path = entry?.path();
        if path.is_dir() {
            files(&path, out)?;
        } else if path.extension().is_some_and(|it| it == "heav") {
            out.push(path);
        }
    }
    Ok(())
}

/// Every file once, side by side, and how many seconds that took.
fn all(files: &[PathBuf], work: impl Fn(&Path) -> Result<()> + Sync) -> Result<f64> {
    let (next, start) = (AtomicUsize::new(0), Instant::now());
    std::thread::scope(|scope| {
        let threads: Vec<_> = (0..8)
            .map(|_| {
                scope.spawn(|| {
                    while let Some(file) = files.get(next.fetch_add(1, Ordering::Relaxed)) {
                        work(file).with_context(|| file.display().to_string())?;
                    }
                    Ok(())
                })
            })
            .collect();
        threads.into_iter().try_for_each(|it| it.join().expect("a thread fell over"))
    })
    .map(|()| start.elapsed().as_secs_f64())
}

/// Reads all arrays and gives them back to nobody, as somebody does who brings them to the card.
fn read(file: &Path) -> Result<()> {
    let file = Blobs::open(file)?;
    for (name, _) in file.names() {
        let mut sum = 0u8;
        file.pour(name, 0..file.size(name)?, |_, part| sum ^= part.iter().fold(0, |sum, it| sum ^ it))?;
        std::hint::black_box(sum);
    }
    Ok(())
}

fn main() -> Result<()> {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let [from, to, rest @ ..] = &words[..] else { anyhow::bail!("press FROM TO [LEVEL]") };
    let level = rest.first().map_or(Ok(19), |it| it.parse())?;
    let (from, to) = (PathBuf::from(from), PathBuf::from(to));
    let mut old = Vec::new();
    files(&from, &mut old)?;
    let there = |file: &Path| to.join(file.strip_prefix(&from).expect("it was found there"));
    let new: Vec<PathBuf> = old.iter().map(|it| there(it)).collect();
    let took = all(&old, |file| press(file, &there(file), level))?;
    let size = |files: &[PathBuf]| files.iter().map(|it| it.metadata().map_or(0, |it| it.len())).sum::<u64>() as f64 / 1e6;
    println!("{} files, {:.0} MB to {:.0} MB in {took:.1} s", old.len(), size(&old), size(&new));
    println!("read by 8 threads: {:.2} s as it was, {:.2} s packed", all(&old, read)?, all(&new, read)?);
    Ok(())
}
