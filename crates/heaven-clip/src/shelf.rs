//! Finished clips, so that nothing is made twice. A clip has the name of its recording and a number for which recording that is
//! and on whom it goes, because two folders can each have a `walk.bvh`. In its header stands what it was made from. When any of
//! that changed or is gone, the clip is made again.

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail, ensure};
use heaven_anim::{Human, Take, retarget};
use heaven_asset::blob::Blobs;
use serde::{Deserialize, Serialize};

use crate::{
    ANYBODY, Controls, Files, Laid, Made, People, Recipe,
    inputs::{real, state},
    open, save, skeleton, write,
};

/// What stands in the header of a clip that can be used again.
#[derive(Serialize, Deserialize)]
pub struct About {
    /// Which recording and on whom.
    of: String,
    /// Of the code that made it.
    version: String,
    inputs: Files,
}

/// What somebody named: a finished clip, or something to make one of.
pub struct Named {
    recipe: Recipe,
    /// Where the files that the recipe names are looked for first.
    beside: PathBuf,
    /// The file itself, or the name of a clip out of Unreal.
    source: String,
    pub name: String,
}

impl Named {
    pub fn who(&self) -> &str {
        self.who_or(ANYBODY)
    }

    pub fn who_or<'a>(&'a self, default: &'a str) -> &'a str {
        self.recipe.on.as_deref().unwrap_or(default)
    }

    /// A clip that is finished and only has to be opened.
    fn finished(&self) -> Option<&Path> {
        let path = Path::new(&self.source);
        (self.recipe.on.is_none() && path.extension().is_some_and(|it| it == "heav")).then_some(path)
    }
}

pub struct Kept {
    pub take: Take,
    /// It comes from a recording of a real person, and nothing made of that leaves its folder.
    pub private: bool,
    /// Everything it was made from.
    pub inputs: Files,
}

/// A clip that lies ready for a scene.
#[derive(Debug, Serialize)]
pub struct Lying {
    pub file: PathBuf,
    pub private: bool,
    pub inputs: Files,
    pub version: String,
}

/// Make a new one for each order, because `people` writes down what was opened.
pub struct Shelf<'a> {
    /// The project.
    pub root: &'a Path,
    /// Of the code that makes clips. Clips of another one are made again.
    pub version: &'a str,
    pub people: &'a dyn People,
}

/// A short number for a text or a file.
fn digest(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |key, byte| (key ^ u64::from(*byte)).wrapping_mul(0x0100_0000_01b3))
}

fn is_recipe(path: &Path, text: &[u8]) -> bool {
    path.extension().is_some_and(|it| it == "json") && serde_json::from_slice(text).is_ok_and(|about: serde_json::Value| about["from"].is_string())
}

impl Shelf<'_> {
    pub fn find(&self, name: &str, on: Option<&str>) -> Result<Named> {
        let inputs = self.people.inputs();
        let places = [
            PathBuf::from(name),
            self.root.join(name),
            self.root.join(format!("BuildData/Motion/Clips/{name}.json")),
            self.root.join(format!("BuildData/Motion/Walks/{name}.json")),
        ];
        let path = places.into_iter().inspect(|path| inputs.note(path)).find(|path| path.is_file()).map(|path| real(&path));
        let whole = |from: String| Recipe { from, ..Recipe::default() };
        let (mut recipe, beside) = match &path {
            Some(path) => {
                // Only a text can be a recipe, and a recording can be large.
                let text = if path.extension().is_some_and(|it| it == "json") {
                    inputs.read(path).with_context(|| format!("opening {}", path.display()))?
                } else {
                    Vec::new()
                };
                if is_recipe(path, &text) {
                    (serde_json::from_slice(&text).with_context(|| format!("reading {}", path.display()))?, path.parent().unwrap_or(Path::new(".")).to_owned())
                } else {
                    (whole(path.to_string_lossy().into_owned()), PathBuf::new())
                }
            }
            None if name.starts_with('/') => (whole(name.into()), PathBuf::new()),
            None => bail!("no clip named {name}: supply a file, a clip recipe, a walk cycle, or an exported Unreal animation"),
        };
        if let Some(who) = on {
            recipe.on = Some(who.into());
        }
        let source = path.unwrap_or_else(|| PathBuf::from(name));
        let stem = |path: &Path| path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        let mut name = stem(&source);
        if ["body", "face"].contains(&name.as_str()) {
            // A solved piece is a folder.
            name = format!("{}-{name}", stem(source.parent().unwrap_or(&source)));
        }
        Ok(Named { recipe, beside, source: source.to_string_lossy().into_owned(), name })
    }

    pub fn make(&self, named: &Named) -> Result<Made> {
        let arkit = self.root.join("BuildData/Motion/arkit.json");
        self.people.inputs().note(&arkit);
        named.recipe.make(&named.beside, self.root, &Controls::read(&arkit)?, self.people).with_context(|| format!("making {}", named.name))
    }

    /// Whether one of these is a recording of a real person, or was made of one.
    fn private(&self, files: &Files) -> bool {
        files.iter().any(|(path, state)| state.is_some() && self.people.inputs().private(Path::new(path)))
    }

    /// Where a clip may go. One of a real person stays with the recordings, no clip replaces a recording, and none replaces what
    /// it was made from.
    fn allowed(&self, to: &Path, private: bool, files: &Files) -> Result<PathBuf> {
        let (inputs, to) = (self.people.inputs(), real(to));
        let results = real(&inputs.results());
        ensure!(
            !private || to.starts_with(&results),
            "this was made of a recording of a real person, so it stays below {} and does not go to {}",
            results.display(),
            to.display()
        );
        ensure!(!inputs.private(&to) || to.starts_with(&results), "{} lies between the recordings. Clips go below {}", to.display(), results.display());
        ensure!(
            !files.iter().any(|(path, state)| state.is_some() && real(Path::new(path)) == to),
            "{} is what the clip is made from. Give it another name with -o",
            to.display()
        );
        Ok(to)
    }

    fn folder(&self, private: bool) -> PathBuf {
        if private { self.people.inputs().results().join("Clips") } else { self.root.join("Saved/Clips") }
    }

    fn about(&self, named: &Named) -> About {
        About {
            of: format!("{} on {}", named.source, named.who_or(self.people.default_person())),
            version: self.version.into(),
            inputs: self.people.inputs().files(),
        }
    }

    /// Saves it where somebody wants it, or else on the shelf. Says where that is.
    pub fn keep(&self, named: &Named, take: &Take, to: Option<&Path>) -> Result<PathBuf> {
        let about = self.about(named);
        let private = self.private(&about.inputs);
        let own = || self.folder(private).join(format!("{}-{:012x}.heav", named.name, digest(about.of.as_bytes()) >> 16));
        let path = self.allowed(&to.map_or_else(own, Path::to_owned), private, &about.inputs)?;
        write(take, &named.name, &path, to.is_none().then_some(&about))?;
        Ok(path)
    }

    /// The clip on the shelf, when it is whole and everything that it was made from is as it was.
    fn kept(&self, named: &Named, private: bool) -> Option<Kept> {
        let own = self.about(named);
        let path = self.folder(private).join(format!("{}-{:012x}.heav", named.name, digest(own.of.as_bytes()) >> 16));
        let head: serde_json::Value = Blobs::open(&path).ok()?.header().ok()?;
        let about = About::deserialize(&head["made"]).ok()?;
        let same = about.of == own.of && about.version == own.version && about.inputs.iter().all(|(path, was)| state(Path::new(path)) == *was);
        let take = same.then(|| open(&path).ok())??;
        let mut inputs = own.inputs;
        inputs.extend(about.inputs);
        Some(Kept { take, private: self.private(&inputs), inputs })
    }

    /// The motion itself, made again only when something changed.
    pub fn take(&self, named: &Named) -> Result<Kept> {
        if let Some(path) = named.finished() {
            let inputs = self.people.inputs().files();
            return Ok(Kept { take: open(path)?, private: self.private(&inputs), inputs });
        }
        // Which of the two it is shows when it is made, because any file it needs can be private.
        if let Some(kept) = [true, false].into_iter().find_map(|private| self.kept(named, private)) {
            return Ok(kept);
        }
        let made = self.make(named)?;
        // Read back, so that nothing can depend on whether it was there already.
        let take = open(&self.keep(named, &made.take, None)?)?;
        let inputs = self.people.inputs().files();
        Ok(Kept { take, private: self.private(&inputs), inputs })
    }

    /// The clip as it plays in a scene, on the bones and the way of a performer. It goes into the folder `into` with a name out
    /// of its content, or to the recordings when it was made of one. `private` says that the way was made of one.
    pub fn lay(&self, named: &Named, laid: &Laid, into: &Path, private: bool) -> Result<Lying> {
        let who = named.who_or(self.people.default_person());
        let human = Human::of(&skeleton(&self.people.bones(who)?)?)?;
        let kept = self.take(named)?;
        let take = laid.lay(&retarget::onto(&kept.take, &human)?, &human)?;
        let private = private || kept.private;
        let mut inputs = kept.inputs;
        inputs.extend(self.people.inputs().files());
        let folder = if private { self.people.inputs().results().join("Takes") } else { into.to_owned() };
        let fresh = self.allowed(&folder.join(format!(".{who}-{}-{}.heav", named.name, std::process::id())), private, &inputs)?;
        save(&take, &named.name, &fresh)?;
        let bytes = std::fs::read(&fresh)?;
        let file = fresh.with_file_name(format!("Take-{who}-{}-{:016x}.heav", named.name, digest(&bytes)));
        // One that is there and whole stays, because other plans look at when it was made. A damaged one is replaced.
        if std::fs::read(&file).is_ok_and(|there| there == bytes) {
            std::fs::remove_file(&fresh)?
        } else {
            std::fs::rename(&fresh, &file)?
        }
        Ok(Lying { file, private, inputs, version: self.version.into() })
    }
}
