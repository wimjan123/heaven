//! Bounded LRU disk cache management for derived scene caches (prints, cushions, solid BVHs).

use std::{
    fs::{self, File},
    path::{Path, PathBuf},
    sync::Mutex,
    time::{Duration, SystemTime},
};

/// Default disk cap for derived scene caches under `heaven_asset::home()/cache/` (4 GiB).
pub const MAX_BYTES: u64 = 4 * 1024 * 1024 * 1024;

/// Avoid rewriting file mtime metadata more often than once per minute on hot cache hits.
const TOUCH_INTERVAL: Duration = Duration::from_secs(60);

static PRUNE_LOCK: Mutex<()> = Mutex::new(());

/// Refresh a cache entry's modification time on hit so LRU eviction keeps recently used entries.
pub fn touch(path: &Path) {
    let Ok(meta) = fs::metadata(path) else { return };
    let needs_touch = meta.modified().ok().and_then(|t| t.elapsed().ok()).is_none_or(|age| age >= TOUCH_INTERVAL);
    if !needs_touch {
        return;
    }
    if let Ok(file) = File::options().write(true).open(path) {
        let _ = file.set_modified(SystemTime::now());
    }
}

fn collect_entries(dir: &Path, depth: usize, out: &mut Vec<(PathBuf, u64, SystemTime)>) {
    if depth == 0 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(ft) = entry.file_type() else { continue };
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            collect_entries(&path, depth - 1, out);
            continue;
        }
        if !ft.is_file() {
            continue;
        }
        // Only manage completed derived cache files (`.bin` / `.heav`), skipping dot-prefixed
        // atomic temp files (e.g. from `Writer::save`), `.tmp.` files, and lock files.
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name.starts_with('.') || name.contains(".tmp.") || !(name.ends_with(".bin") || name.ends_with(".heav")) {
            continue;
        }
        if let Ok(meta) = entry.metadata() {
            let mtime = meta.modified().unwrap_or(SystemTime::UNIX_EPOCH);
            out.push((path, meta.len(), mtime));
        }
    }
}

/// Evict the least-recently-used files under `root` whenever total bytes exceed `max_bytes`,
/// pruning down to 90% of `max_bytes` for hysteresis. Returns the number of removed files.
pub fn prune(root: &Path, max_bytes: u64) -> usize {
    let _guard = PRUNE_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let lock_path = root.join(".prune.lock");
    let _flock = fs::OpenOptions::new().create(true).read(true).write(true).truncate(false).open(&lock_path).ok().and_then(|f| f.try_lock().ok().map(|()| f));
    if lock_path.exists() && _flock.is_none() {
        // Another process is actively pruning this cache directory.
        return 0;
    }
    let mut files = Vec::new();
    collect_entries(root, 4, &mut files);
    let mut total: u64 = files.iter().map(|(_, len, _)| *len).sum();
    if total <= max_bytes {
        return 0;
    }
    let target = (max_bytes / 10) * 9;
    files.sort_by_key(|(_, _, mtime)| *mtime);
    let mut removed = 0usize;
    for (path, len, _) in files {
        if total <= target {
            break;
        }
        if fs::remove_file(&path).is_ok() {
            total = total.saturating_sub(len);
            removed += 1;
        }
    }
    removed
}

/// Prune the default derived scene cache directory (`heaven_asset::home()/cache/`) to [`MAX_BYTES`].
pub fn prune_default() -> usize {
    prune(&crate::home().join("cache"), MAX_BYTES)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prune_evicts_oldest_entries_and_respects_touch_and_tmp_files() {
        let root = std::env::temp_dir().join(format!("heaven-disk-cache-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let sub = root.join("solids");
        fs::create_dir_all(&sub).unwrap();

        let p1 = sub.join("a.heav");
        let p2 = sub.join("b.heav");
        let p3 = sub.join("c.heav");
        let tmp = sub.join("d.tmp.123");
        let dot_tmp = sub.join(".e.heav.42.0");
        for (p, age_secs) in [(&p1, 300u64), (&p2, 200), (&p3, 100), (&tmp, 400), (&dot_tmp, 400)] {
            fs::write(p, vec![0u8; 100]).unwrap();
            let old = SystemTime::now() - Duration::from_secs(age_secs);
            File::options().write(true).open(p).unwrap().set_modified(old).unwrap();
        }
        // Touch p1 so it becomes the newest entry (p2 is now the oldest non-tmp file).
        touch(&p1);
        // Total non-tmp = 300 bytes; cap = 250 -> target = 225 -> must evict p2 (100 bytes), leaving p1 + p3 (200 bytes) + untouched temps.
        let removed = prune(&root, 250);
        assert_eq!(removed, 1);
        assert!(p1.exists(), "touched file must stay");
        assert!(!p2.exists(), "oldest untouched file must be evicted");
        assert!(p3.exists(), "newer file must stay");
        assert!(tmp.exists(), "in-flight .tmp file must not be touched");
        assert!(dot_tmp.exists(), "dot-prefixed Writer::save temp file must not be touched");

        let _ = fs::remove_dir_all(&root);
    }
}
