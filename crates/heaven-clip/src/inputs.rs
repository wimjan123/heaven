//! What a clip is made from. Whoever opens a file for it writes that down here, so nobody has to know beforehand which files a
//! recording needs, and none can be forgotten.

use std::{
    collections::BTreeMap,
    path::{Component, Path, PathBuf},
    sync::Mutex,
    time::UNIX_EPOCH,
};

/// The size of a file and when it changed, in nanoseconds. None for one that was looked for and is not there.
pub type State = Option<(u64, u64)>;

/// By their whole path, as text because that is how a plan and a clip keep them.
pub type Files = BTreeMap<String, State>;

pub fn state(path: &Path) -> State {
    let about = path.metadata().ok()?;
    Some((about.len(), u64::try_from(about.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_nanos()).ok()?))
}

/// Where a path really is, through every link, also when its end does not exist yet.
pub fn real(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for part in std::path::absolute(path).unwrap_or_else(|_| path.into()).components() {
        match part {
            Component::ParentDir => {
                out.pop();
            }
            part => out.push(part),
        }
        if let Ok(real) = out.canonicalize() {
            out = real;
        }
    }
    out
}

/// Read a data file and register live changes even without an [`Inputs`] instance.
pub(crate) fn bytes(path: &Path) -> std::io::Result<Vec<u8>> {
    heaven_asset::live::opens(path);
    std::fs::read(path)
}

/// Every file that was opened for a clip, and where the recordings of real people are.
#[derive(Debug)]
pub struct Inputs {
    recordings: PathBuf,
    seen: Mutex<Files>,
}

impl Default for Inputs {
    /// Use `CAPTURE_HOME` when set, otherwise `~/MotionCapture`.
    fn default() -> Self {
        let own = std::env::var_os("CAPTURE_HOME").map(PathBuf::from);
        Self::of(&own.unwrap_or_else(|| PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join("MotionCapture")))
    }
}

impl Inputs {
    pub fn of(recordings: &Path) -> Self {
        Self { recordings: recordings.into(), seen: Mutex::default() }
    }

    /// Call this before a file is opened. When it changes while somebody reads it, the clip counts as old.
    pub fn note(&self, path: &Path) {
        // A folder is no input, and it changes with everything that comes to lie in it.
        if path.is_dir() {
            return;
        }
        heaven_asset::live::opens(path);
        let path = std::path::absolute(path).unwrap_or_else(|_| path.into());
        self.seen.lock().expect("nobody stops half way").entry(path.to_string_lossy().into_owned()).or_insert_with(|| state(&path));
    }

    pub fn read(&self, path: &Path) -> std::io::Result<Vec<u8>> {
        self.note(path);
        std::fs::read(path)
    }

    pub fn files(&self) -> Files {
        self.seen.lock().expect("nobody stops half way").clone()
    }

    /// Where recordings of real people are. They stay there.
    pub fn recordings(&self) -> &Path {
        &self.recordings
    }

    /// The only folder for what is made of a recording of a real person.
    pub fn results(&self) -> PathBuf {
        self.recordings.join("Results")
    }

    /// Whether somebody may write something there that shows a real person: only in the folder that stays with the recordings.
    pub fn keeps(&self, to: &Path) -> bool {
        real(to).starts_with(real(&self.results()))
    }

    /// Whether this is a recording of a real person, or was made of one.
    pub fn private(&self, path: &Path) -> bool {
        real(path).starts_with(real(&self.recordings))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_shows_a_real_person_only_goes_beside_the_recordings() {
        let inputs = Inputs::of(Path::new("/nobody/MotionCapture"));
        assert!(inputs.keeps(Path::new("/nobody/MotionCapture/Results/Pictures/a.png")));
        for to in ["/tmp/a.png", "/nobody/MotionCapture/a.png", "/nobody/MotionCapture/Results/../iPhone/a.png", "/nobody/MotionCapture/ResultsElsewhere/a.png"]
        {
            assert!(!inputs.keeps(Path::new(to)), "{to}");
        }
    }
}
