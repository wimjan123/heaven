//! Keeps the pipelines that the driver made, together with those that other programs kept meanwhile.

use std::{
    io::Write,
    path::{Path, PathBuf},
    sync::Mutex,
    thread::JoinHandle,
    time::{Duration, Instant},
};

use ash::vk;

use crate::Gpu;

/// So long after the last new pipeline all of them are written down, also when the program is stopped hard later.
const RESTS: Duration = Duration::from_secs(3);
/// Bytes above which the old ones are let go, because most of them are of shaders that changed since.
const MOST: usize = 512 << 20;

#[derive(Default)]
pub(crate) struct Kept {
    /// When the last pipeline was made that is in no file yet.
    fresh: Mutex<Option<Instant>>,
    writes: Mutex<Option<JoinHandle<()>>>,
}

/// Whether the driver would take these bytes: they begin with 32 bytes that say so.
fn is_whole(data: &[u8]) -> bool {
    data.len() >= 32 && data[..4] == 32_u32.to_le_bytes() && data[4..8] == 1_u32.to_le_bytes()
}

/// Writes what is in `live` into the file, beside what is there already.
///
/// # Safety
/// `live` belongs to this device, and neither goes while this runs.
unsafe fn keep(raw: &ash::Device, live: vk::PipelineCache, file: &Path) -> anyhow::Result<()> {
    // Two programs that read, merge and write at the same time would still lose what one of them made.
    let lock = std::fs::File::options().create(true).truncate(false).write(true).open(file.with_extension("lock"))?;
    lock.lock()?;
    let there = std::fs::read(file).unwrap_or_default();
    let there = if there.len() <= MOST && is_whole(&there) { there } else { Vec::new() };
    // SAFETY: as above, and nobody else knows the new one.
    let data = unsafe {
        let all = raw.create_pipeline_cache(&vk::PipelineCacheCreateInfo::default().initial_data(&there), None)?;
        let data = raw.merge_pipeline_caches(all, &[live]).and_then(|()| raw.get_pipeline_cache_data(all));
        raw.destroy_pipeline_cache(all, None);
        data?
    };
    // Moved into place whole, for whoever reads it without asking.
    let beside: PathBuf = file.with_file_name(format!(".pipelines.{}", std::process::id()));
    let written = std::fs::File::create(&beside)
        .and_then(|mut it| {
            it.write_all(&data)?;
            // On the disk before it has the name, or a computer that stops now has a file of nothing there.
            it.sync_all()
        })
        // Closed by now, because Windows does not move a file that somebody has open.
        .and_then(|()| std::fs::rename(&beside, file));
    if written.is_err() {
        let _ = std::fs::remove_file(beside);
    }
    Ok(written?)
}

/// The same for the file of this computer. It only costs time when that does not work, so it says so and nothing stops.
///
/// # Safety
/// As for [`keep`].
unsafe fn keeps(raw: &ash::Device, live: vk::PipelineCache) {
    let file = file();
    // SAFETY: as above.
    if let Err(why) = unsafe { keep(raw, live, &file) } {
        eprintln!("the next start is slow, because {} was not written: {why:#}", file.display());
    }
}

/// What programs kept before, or nothing when the driver would not know it. Nobody has to wait for whoever writes: that one moves a
/// whole file into place.
pub(crate) fn there() -> Vec<u8> {
    std::fs::read(file()).ok().filter(|it| it.len() <= MOST && is_whole(it)).unwrap_or_default()
}

fn file() -> PathBuf {
    crate::device::kept().join("pipelines.bin")
}

impl Gpu {
    /// The driver made a pipeline.
    pub(crate) fn made_pipeline(&self) {
        *self.kept.fresh.lock().unwrap() = Some(Instant::now());
    }

    /// Writes the pipelines down on a thread of its own as soon as no new ones come any more.
    pub(crate) fn keeps_pipelines(&self) {
        let mut writes = self.kept.writes.lock().unwrap();
        if writes.as_ref().is_some_and(|it| !it.is_finished()) || self.kept.fresh.lock().unwrap().take_if(|it| it.elapsed() > RESTS).is_none() {
            return;
        }
        let (raw, live) = (self.core.raw.clone(), self.pipelines);
        // SAFETY: `lets_go_of_pipelines` waits for this thread before any of it goes, and the driver lets several threads use one.
        *writes = Some(std::thread::spawn(move || unsafe { keeps(&raw, live) }));
    }

    /// The same at the end, for the pipelines that no file has yet.
    pub(crate) fn lets_go_of_pipelines(&self) {
        if let Some(it) = self.kept.writes.lock().unwrap().take() {
            let _ = it.join();
        }
        if self.kept.fresh.lock().unwrap().take().is_some() {
            // SAFETY: the device is still there.
            unsafe { keeps(&self.core.raw, self.pipelines) };
        }
    }
}

#[test]
fn what_another_program_kept_stays() {
    if std::env::var_os("HEAVEN_NO_CARD").is_some() {
        return;
    }
    let folder = std::env::temp_dir().join(format!("heaven-keep-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("one.slang"), "[shader(\"compute\")] [numthreads(1,1,1)] void one() {}").unwrap();
    std::fs::write(folder.join("two.slang"), "[shader(\"compute\")] [numthreads(2,1,1)] void two() {}").unwrap();
    let file = folder.join("pipelines.bin");
    let gpu = Gpu::new(None).unwrap();
    let raw = &gpu.core.raw;
    let size = |name: &str| {
        // SAFETY: each cache is only used here and goes at the end.
        unsafe {
            let own = raw.create_pipeline_cache(&vk::PipelineCacheCreateInfo::default(), None).unwrap();
            crate::shader::tried(&gpu, &folder, name, own).unwrap();
            keep(raw, own, &file).unwrap();
            raw.destroy_pipeline_cache(own, None);
        }
        std::fs::metadata(&file).unwrap().len()
    };
    let one = size("one");
    let both = size("two");
    assert!(both > one, "the second program wrote {both} bytes over the {one} of the first");
    assert_eq!(size("one"), both, "what is there already comes in only once");
    std::fs::write(&file, b"half a file").unwrap();
    assert!(size("one") >= 32, "a broken file is made again");
    std::fs::remove_dir_all(folder).unwrap();
}
