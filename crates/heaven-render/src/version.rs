//! The renderer and its shaders share binary layouts. Reject mismatched sources before a shader can read stale GPU addresses.

use std::{
    hash::{DefaultHasher, Hasher},
    path::Path,
};

/// A number for everything in this folder. None when it is not there, as in a game without its source.
pub fn of(source: &Path) -> Option<String> {
    let mut files: Vec<_> = std::fs::read_dir(source).ok()?.filter_map(|it| Some(it.ok()?.path())).filter(|it| it.is_file()).collect();
    files.sort();
    let mut hash = DefaultHasher::new();
    for file in &files {
        hash.write(file.file_name()?.as_encoded_bytes());
        hash.write(&std::fs::read(file).ok()?);
    }
    Some(format!("{:016x}", hash.finish()))
}
