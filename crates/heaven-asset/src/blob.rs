//! One container for every file: a readable header in JSON and plain arrays behind it.
//!
//! ```text
//! 4 bytes   "HEAV"
//! u32       version, 1
//! u64       length of the header in bytes
//! header    JSON in UTF-8, with "kind" and "blobs": {name: {"at": bytes from the first blob, "count": rows, "type": "f32x3"}}
//! zeros     up to the next multiple of 64
//! blobs     each one begins on a multiple of 64
//! ```
//!
//! Everything is little endian. A type is `u8`, `u16`, `u32`, `i16`, `i32`, `f16` or `f32`, with `xN` behind it for N in a row.
//! Python reads it with numpy in a few lines, so a look inside never needs the engine.

use std::{
    collections::BTreeMap,
    fs::File,
    io::Write,
    ops::Range,
    path::Path,
    sync::atomic::{AtomicU32, Ordering},
};

use anyhow::{Context, Result, ensure};
use bytemuck::{AnyBitPattern, NoUninit};
use memmap2::Mmap;
use serde::{Deserialize, Serialize, de::DeserializeOwned};

const MAGIC: &[u8; 4] = b"HEAV";
const VERSION: u32 = 1;
const ALIGN: usize = 64;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entry {
    pub at: u64,
    pub count: u64,
    #[serde(rename = "type")]
    pub kind: String,
}

/// Bytes of one row, such as 12 for `f32x3`.
fn row(kind: &str) -> Option<usize> {
    let (scalar, many) = kind.split_once('x').unwrap_or((kind, "1"));
    let size = match scalar {
        "u8" => 1,
        "u16" | "i16" | "f16" => 2,
        "u32" | "i32" | "f32" => 4,
        _ => return None,
    };
    Some(size * many.parse::<usize>().ok()?)
}

/// An open file. The arrays stay on disk until somebody reads them.
pub struct Blobs {
    map: Mmap,
    base: usize,
    entries: BTreeMap<String, Entry>,
    header: serde_json::Value,
}

impl Blobs {
    pub fn open(path: &Path) -> Result<Self> {
        crate::trail::note(path);
        Self::open_cache(path)
    }

    /// Open a `.heav` cache file without registering it in asset trail/hot-reload tracking.
    pub fn open_cache(path: &Path) -> Result<Self> {
        let file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
        // SAFETY: baked and cache files are written under a temporary name and moved into place, so nobody changes one that is open.
        let map = unsafe { Mmap::map(&file)? };
        Self::parse(map).with_context(|| format!("reading {}", path.display()))
    }

    fn parse(map: Mmap) -> Result<Self> {
        ensure!(map.len() >= 16 && &map[..4] == MAGIC, "this is not a file of the engine");
        let version = u32::from_le_bytes(map[4..8].try_into()?);
        ensure!(version == VERSION, "version {version} is not {VERSION}. Bake it again");
        let length = usize::try_from(u64::from_le_bytes(map[8..16].try_into()?))?;
        let end = length.checked_add(16).filter(|end| *end <= map.len()).context("the header is cut off")?;
        let header: serde_json::Value = serde_json::from_slice(&map[16..end])?;
        let entries: BTreeMap<String, Entry> = serde_json::from_value(header.get("blobs").cloned().unwrap_or_default())?;
        let base = end.next_multiple_of(ALIGN);
        for (name, entry) in &entries {
            let size = row(&entry.kind).with_context(|| format!("{name} has the unknown type {}", entry.kind))? as u64;
            let until = entry.count.checked_mul(size).and_then(|bytes| bytes.checked_add(entry.at)).and_then(|end| end.checked_add(base as u64));
            ensure!(until.is_some_and(|until| until <= map.len() as u64), "{name} runs past the end of the file");
        }
        Ok(Self { map, base, entries, header })
    }

    pub fn kind(&self) -> &str {
        self.header.get("kind").and_then(|kind| kind.as_str()).unwrap_or_default()
    }

    pub fn header<T: DeserializeOwned>(&self) -> Result<T> {
        Ok(T::deserialize(&self.header)?)
    }

    pub fn has(&self, name: &str) -> bool {
        self.entries.contains_key(name)
    }

    pub fn names(&self) -> impl Iterator<Item = (&str, &Entry)> {
        self.entries.iter().map(|(name, entry)| (name.as_str(), entry))
    }

    fn range(&self, name: &str) -> Result<Range<usize>> {
        let entry = self.entries.get(name).with_context(|| format!("there is no {name} in it"))?;
        let at = self.base + entry.at as usize;
        Ok(at..at + entry.count as usize * row(&entry.kind).expect("checked when it was opened"))
    }

    pub fn bytes(&self, name: &str) -> Result<&[u8]> {
        Ok(&self.map[self.range(name)?])
    }

    /// An array as it lies in the file. Refuses a type of another size, so a changed format never turns into noise.
    pub fn get<T: AnyBitPattern>(&self, name: &str) -> Result<&[T]> {
        let entry = &self.entries.get(name).with_context(|| format!("there is no {name} in it"))?;
        let size = row(&entry.kind).expect("checked when it was opened");
        ensure!(size == size_of::<T>(), "{name} holds {} of {size} bytes, not of {}", entry.kind, size_of::<T>());
        bytemuck::try_cast_slice(self.bytes(name)?).map_err(|error| anyhow::anyhow!("{name}: {error}"))
    }
}

/// Collects arrays and writes them in one go.
#[derive(Default)]
pub struct Writer {
    entries: BTreeMap<String, Entry>,
    data: Vec<u8>,
}

impl Writer {
    /// Build an in-memory container backed by an anonymous mapping so generated
    /// geometry can be uploaded without writing temporary files to disk.
    pub fn memory<T: Serialize>(self, kind: &str, header: &T) -> Result<Blobs> {
        let mut header = serde_json::to_value(header)?;
        let fields = header.as_object_mut().context("a header is a struct")?;
        fields.insert("kind".into(), kind.into());
        fields.insert("blobs".into(), serde_json::to_value(&self.entries)?);
        let mut bytes = memmap2::MmapMut::map_anon(self.data.len().max(1))?;
        bytes[..self.data.len()].copy_from_slice(&self.data);
        Ok(Blobs { map: bytes.make_read_only()?, base: 0, entries: self.entries, header })
    }

    pub fn put<T: NoUninit>(&mut self, name: &str, kind: &str, rows: &[T]) -> &mut Self {
        assert_eq!(row(kind), Some(size_of::<T>()), "{name} is not {kind}");
        self.data.resize(self.data.len().next_multiple_of(ALIGN), 0);
        self.entries.insert(name.into(), Entry { at: self.data.len() as u64, count: rows.len() as u64, kind: kind.into() });
        self.data.extend_from_slice(bytemuck::cast_slice(rows));
        self
    }

    /// An array out of another file, as it lies there.
    pub fn copy(&mut self, name: &str, kind: &str, bytes: &[u8]) -> &mut Self {
        let size = row(kind).unwrap_or(1);
        self.data.resize(self.data.len().next_multiple_of(ALIGN), 0);
        self.entries.insert(name.into(), Entry { at: self.data.len() as u64, count: (bytes.len() / size) as u64, kind: kind.into() });
        self.data.extend_from_slice(bytes);
        self
    }

    /// Writes beside the target and moves it into place, so a reader sees the old file or the new one and never half of it.
    pub fn save<T: Serialize>(&self, path: &Path, kind: &str, header: &T) -> Result<()> {
        let mut json = serde_json::to_value(header)?;
        let fields = json.as_object_mut().context("a header is a struct")?;
        fields.insert("kind".into(), kind.into());
        fields.insert("blobs".into(), serde_json::to_value(&self.entries)?);
        let json = serde_json::to_vec(&json)?;
        let folder = path.parent().context("a file needs a folder")?;
        std::fs::create_dir_all(folder)?;
        // Threads of one program may bake the same file at the same time, and so may programs.
        static SAVED: AtomicU32 = AtomicU32::new(0);
        let beside = folder.join(format!(
            ".{}.{}.{}",
            path.file_name().unwrap_or_default().to_string_lossy(),
            std::process::id(),
            SAVED.fetch_add(1, Ordering::Relaxed)
        ));
        let written = self.write(&beside, &json).and_then(|()| Ok(std::fs::rename(&beside, path)?));
        if written.is_err() {
            // A full disk is no reason to leave half a file on it.
            let _ = std::fs::remove_file(&beside);
        }
        written.with_context(|| format!("writing {}", path.display()))
    }

    fn write(&self, to: &Path, json: &[u8]) -> Result<()> {
        let mut file = File::create(to)?;
        file.write_all(MAGIC)?;
        file.write_all(&VERSION.to_le_bytes())?;
        file.write_all(&(json.len() as u64).to_le_bytes())?;
        file.write_all(json)?;
        file.write_all(&vec![0; (16 + json.len()).next_multiple_of(ALIGN) - 16 - json.len()])?;
        file.write_all(&self.data)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Serialize, Deserialize, PartialEq, Debug)]
    struct Header {
        name: String,
    }

    #[test]
    fn a_file_comes_back_as_it_was_written() {
        let path = std::env::temp_dir().join(format!("heaven-blob-{}", std::process::id()));
        let points = [[1.0f32, 2.0, 3.0], [4.0, 5.0, 6.0]];
        let mut writer = Writer::default();
        writer.put("odd", "u8", &[7u8, 8, 9]).put("points", "f32x3", &points);
        writer.save(&path, "test", &Header { name: "Sample".into() }).unwrap();
        let blobs = Blobs::open(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!(blobs.kind(), "test");
        assert_eq!(blobs.header::<Header>().unwrap(), Header { name: "Sample".into() });
        assert_eq!(blobs.get::<[f32; 3]>("points").unwrap(), points);
        assert_eq!(blobs.get::<u8>("odd").unwrap(), [7, 8, 9]);
        assert!(blobs.get::<[f32; 4]>("points").is_err(), "another size is refused");
        assert!(blobs.get::<u8>("nothing").is_err());

        let mem = writer.memory("test", &Header { name: "InMemory".into() }).unwrap();
        assert_eq!(mem.kind(), "test");
        assert_eq!(mem.header::<Header>().unwrap(), Header { name: "InMemory".into() });
        assert_eq!(mem.get::<[f32; 3]>("points").unwrap(), points);
        assert_eq!(mem.get::<u8>("odd").unwrap(), [7, 8, 9]);
    }
}
