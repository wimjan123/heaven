//! Whether a file is still the one that somebody read. Everything in the engine that follows a file asks this, and nothing else.
//!
//! The time of writing says too little by itself. A disk can give two saves within some milliseconds, and on some disks within two
//! seconds, the same time, and an editor that empties a file before it fills it saves twice. So a file that was written only just
//! before somebody read it is held by its content as well, until its time has become old enough to tell the next save apart.

use std::{
    hash::Hasher,
    path::Path,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, SystemTime},
};

/// No disk that we know counts in longer steps than this.
const COARSE: Duration = Duration::from_millis(2100);
/// Nobody writes a file by hand that is larger. What a program bakes is moved into place when it is whole.
const BY_HAND: u64 = 16 << 20;

/// What a disk says about a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct About {
    written: SystemTime,
    size: u64,
    /// When anything about it last changed, which no program can set. Only where the system has it.
    changed: Option<(i64, i64)>,
}

impl About {
    /// None for one that is not there.
    pub fn of(path: &Path) -> Option<Self> {
        let it = path.metadata().ok()?;
        #[cfg(unix)]
        let changed = {
            use std::os::unix::fs::MetadataExt;
            Some((it.ctime(), it.ctime_nsec()))
        };
        #[cfg(not(unix))]
        let changed = None;
        Some(Self { written: it.modified().ok()?, size: it.len(), changed })
    }

    /// Another save could still get the same time. A time that has yet to come tells nothing either.
    fn is_young(&self) -> bool {
        let young = |at: SystemTime| at.elapsed().map_or(true, |it| it < COARSE);
        let changed =
            self.changed.and_then(|(seconds, nanos)| SystemTime::UNIX_EPOCH.checked_add(Duration::new(seconds.try_into().ok()?, nanos.try_into().ok()?)));
        self.size <= BY_HAND && (young(self.written) || changed.is_some_and(young))
    }
}

fn content(path: &Path) -> Option<u64> {
    let mut hash = std::hash::DefaultHasher::new();
    hash.write(&std::fs::read(path).ok()?);
    Some(hash.finish())
}

/// A file as it was when somebody read it, also when it was not there. Make one before the reading, or a save in between is lost.
#[derive(Clone, Debug)]
pub struct Seen {
    about: Option<About>,
    /// For one that was young.
    content: Option<u64>,
    /// It has grown old without a change, so from here on its time is enough.
    settled: Arc<AtomicBool>,
}

impl Seen {
    pub fn of(path: &Path) -> Self {
        crate::trace::count(crate::trace::Metric::SeenOf);
        let about = About::of(path);
        let content = about.filter(About::is_young).and_then(|_| content(path));
        Self { about, content, settled: Arc::new(AtomicBool::new(content.is_none())) }
    }

    /// Whether this is still the same file.
    pub fn is_still(&self, path: &Path) -> bool {
        crate::trace::count(crate::trace::Metric::SeenIsStill);
        self.is(path, About::of(path))
    }

    /// The same for whoever just asked the disk about it.
    pub(crate) fn is(&self, path: &Path, now: Option<About>) -> bool {
        if now != self.about {
            return false;
        }
        if self.settled.load(Ordering::Relaxed) {
            return true;
        }
        // First the age and then the content, so that a save after this look has another time.
        let old = now.is_none_or(|it| !it.is_young());
        let same = content(path) == self.content;
        if same && old {
            self.settled.store(true, Ordering::Relaxed);
        }
        same
    }

    /// Whether somebody saw the same thing at another time.
    pub fn same(&self, other: &Self) -> bool {
        self.about == other.about && self.content.zip(other.content).is_none_or(|(a, b)| a == b)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_saves_with_the_same_time_and_size_are_two() {
        let path = std::env::temp_dir().join(format!("heaven-seen-{}", std::process::id()));
        let save = |text: &str, at: SystemTime| {
            std::fs::write(&path, text).unwrap();
            std::fs::File::options().write(true).open(&path).unwrap().set_modified(at).unwrap();
        };
        let now = SystemTime::now();
        save("one", now);
        let mut seen = Seen::of(&path);
        // As a disk without the second time has it.
        let coarse = |it: &mut Seen| it.about = it.about.map(|it| About { changed: None, ..it });
        coarse(&mut seen);
        let still = |seen: &Seen| seen.is(&path, About::of(&path).map(|it| About { changed: None, ..it }));
        assert!(still(&seen) && still(&seen));
        save("two", now);
        assert!(!still(&seen), "the same time and the same size, and other words");
        save("three", now);
        assert!(!still(&seen), "the same time and another size");
        save("one", now);
        assert!(still(&seen), "nothing changed after all");
        // Once it is old, its time is enough and nobody reads it again.
        let long_ago = now - Duration::from_secs(60);
        save("old", long_ago);
        let mut seen = Seen::of(&path);
        coarse(&mut seen);
        seen.settled.store(false, Ordering::Relaxed);
        assert!(still(&seen) && seen.settled.load(Ordering::Relaxed));
        std::fs::remove_file(&path).unwrap();
        assert!(!still(&seen) && Seen::of(&path).is_still(&path), "one that is gone is another one, and stays so");
    }
}
