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
//! Version 2 is the same, with some arrays packed without loss. Such an entry has `"packed"` with the rows of each piece, how those are
//! laid, and where every piece ends. [`press`] makes one out of a file of version 1, for a game that somebody carries along.
//!
//! Everything is little endian. A type is `u8`, `u16`, `u32`, `i16`, `i32`, `f16` or `f32`, with `xN` behind it for N in a row.
//! Python reads it with numpy in a few lines, so a look inside never needs the engine.

mod pieces;

use std::{
    borrow::Cow,
    collections::BTreeMap,
    fs::File,
    io::Write,
    ops::Range,
    path::Path,
    sync::{
        OnceLock,
        atomic::{AtomicU32, Ordering},
    },
};

use anyhow::{Context, Result, ensure};
use bytemuck::{AnyBitPattern, NoUninit, Pod};
use memmap2::Mmap;
use pieces::Pieces;
use serde::{Deserialize, Serialize, de::DeserializeOwned};

const MAGIC: &[u8; 4] = b"HEAV";
const VERSION: u32 = 1;
/// With arrays in pieces.
const PACKED: u32 = 2;
const ALIGN: usize = 64;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Entry {
    pub at: u64,
    pub count: u64,
    #[serde(rename = "type")]
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    packed: Option<Pieces>,
}

impl Entry {
    /// Bytes of a row, of all of them, and of what lies in the file.
    fn sizes(&self) -> Option<(usize, u64, u64)> {
        let row = row(&self.kind)?;
        let all = self.count.checked_mul(row as u64)?;
        Some((row, all, self.packed.as_ref().map_or(all, Pieces::size)))
    }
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
    /// Packed arrays that somebody asked for as a whole. On 8 bytes, which is enough for every type.
    whole: BTreeMap<String, OnceLock<Vec<u64>>>,
    header: serde_json::Value,
}

impl Blobs {
    pub fn open(path: &Path) -> Result<Self> {
        crate::trail::note(path);
        let file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
        // SAFETY: baked and raw files are written under a temporary name and moved into place, so nobody changes one that is open.
        let map = unsafe { Mmap::map(&file)? };
        Self::parse(map).with_context(|| format!("reading {}", path.display()))
    }

    /// One that is in memory already.
    pub fn parse(map: Mmap) -> Result<Self> {
        ensure!(map.len() >= 16 && &map[..4] == MAGIC, "this is not a file of the engine");
        let version = u32::from_le_bytes(map[4..8].try_into()?);
        ensure!([VERSION, PACKED].contains(&version), "version {version} is not {VERSION} or {PACKED}. Bake it again");
        let length = usize::try_from(u64::from_le_bytes(map[8..16].try_into()?))?;
        let end = length.checked_add(16).filter(|end| *end <= map.len()).context("the header is cut off")?;
        let header: serde_json::Value = serde_json::from_slice(&map[16..end])?;
        let entries: BTreeMap<String, Entry> = serde_json::from_value(header.get("blobs").cloned().unwrap_or_default())?;
        let base = end.next_multiple_of(ALIGN);
        for (name, entry) in &entries {
            let (row, _, size) = entry.sizes().with_context(|| format!("{name} has the unknown type {} or runs on", entry.kind))?;
            if let Some(pieces) = &entry.packed {
                pieces.check(entry.count, row).with_context(|| name.clone())?;
            }
            let until = size.checked_add(entry.at).and_then(|end| end.checked_add(base as u64));
            ensure!(until.is_some_and(|until| until <= map.len() as u64), "{name} runs past the end of the file");
        }
        let whole = entries.iter().filter(|(_, it)| it.packed.is_some()).map(|(name, _)| (name.clone(), OnceLock::new())).collect();
        Ok(Self { map, base, entries, whole, header })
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

    /// Whether it came with this array, also when only the header went along in a packed game. That names them all in `"had"`, because some
    /// questions are about what there was and not about what is in it.
    pub fn had(&self, name: &str) -> bool {
        self.has(name) || self.header["had"].as_array().is_some_and(|it| it.iter().any(|it| it == name))
    }

    pub fn names(&self) -> impl Iterator<Item = (&str, &Entry)> {
        self.entries.iter().map(|(name, entry)| (name.as_str(), entry))
    }

    fn entry(&self, name: &str) -> Result<&Entry> {
        self.entries.get(name).with_context(|| format!("there is no {name} in it"))
    }

    /// An array as it lies in the file, packed or not, with the bytes of a row and of all of them.
    fn stored(&self, name: &str) -> Result<(&Entry, &[u8], usize, usize)> {
        let entry = self.entry(name)?;
        let (row, all, stored) = entry.sizes().expect("checked when it was opened");
        let at = self.base + entry.at as usize;
        Ok((entry, &self.map[at..at + stored as usize], row, all as usize))
    }

    /// Bytes of an array, without a look at it.
    pub fn size(&self, name: &str) -> Result<usize> {
        Ok(self.stored(name)?.3)
    }

    /// Rows that are packed together, or nothing for an array that lies there as it is.
    pub fn piece(&self, name: &str) -> Option<usize> {
        self.entries.get(name)?.packed.as_ref().map(Pieces::rows)
    }

    /// The whole array. A packed one is unpacked once and then stays as long as the file is open, so whoever needs a part of something large
    /// asks [`Blobs::rows`] or [`Blobs::pour`].
    pub fn bytes(&self, name: &str) -> Result<&[u8]> {
        let (_, stored, _, all) = self.stored(name)?;
        let Some(whole) = self.whole.get(name) else { return Ok(stored) };
        if whole.get().is_none() {
            let mut out = vec![0u64; all.div_ceil(8)];
            let to: &mut [u8] = bytemuck::cast_slice_mut(&mut out);
            self.pour(name, 0..all, |at, part| to[at..at + part.len()].copy_from_slice(part))?;
            // When two ask at once, both have the same.
            let _ = whole.set(out);
        }
        Ok(&bytemuck::cast_slice(whole.get().expect("it was set just now"))[..all])
    }

    /// Hands over some bytes of an array, a part at a time and in order, with how many came before. Nothing of it stays in memory.
    pub fn pour(&self, name: &str, range: Range<usize>, mut to: impl FnMut(usize, &[u8])) -> Result<()> {
        let (entry, stored, row, all) = self.stored(name)?;
        ensure!(range.start <= range.end && range.end <= all, "{name} has {all} bytes, and somebody asks for {range:?}");
        match &entry.packed {
            Some(pieces) => pieces.pour(stored, row, all, range, to).with_context(|| format!("unpacking {name}")),
            None => {
                to(0, &stored[range]);
                Ok(())
            }
        }
    }

    /// Some rows of an array. Of a packed one only the pieces that they lie in are unpacked.
    pub fn rows<T: Pod>(&self, name: &str, range: Range<usize>) -> Result<Cow<'_, [T]>> {
        if !self.whole.contains_key(name) {
            return self.get(name)?.get(range.clone()).map(Cow::Borrowed).with_context(|| format!("{name} has no rows {range:?}"));
        }
        self.fits::<T>(name)?;
        let mut out = vec![T::zeroed(); range.len()];
        let to: &mut [u8] = bytemuck::cast_slice_mut(&mut out);
        let size = size_of::<T>();
        self.pour(name, range.start * size..range.end * size, |at, part| to[at..at + part.len()].copy_from_slice(part))?;
        Ok(Cow::Owned(out))
    }

    fn fits<T>(&self, name: &str) -> Result<()> {
        let entry = self.entry(name)?;
        let size = row(&entry.kind).expect("checked when it was opened");
        ensure!(size == size_of::<T>(), "{name} holds {} of {size} bytes, not of {}", entry.kind, size_of::<T>());
        Ok(())
    }

    /// An array as it lies in the file. Refuses a type of another size, so a changed format never turns into noise.
    pub fn get<T: AnyBitPattern>(&self, name: &str) -> Result<&[T]> {
        self.fits::<T>(name)?;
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
        Ok(Blobs { map: bytes.make_read_only()?, base: 0, entries: self.entries, whole: BTreeMap::new(), header })
    }

    pub fn put<T: NoUninit>(&mut self, name: &str, kind: &str, rows: &[T]) -> &mut Self {
        assert_eq!(row(kind), Some(size_of::<T>()), "{name} is not {kind}");
        self.data.resize(self.data.len().next_multiple_of(ALIGN), 0);
        self.entries.insert(name.into(), Entry { at: self.data.len() as u64, count: rows.len() as u64, kind: kind.into(), packed: None });
        self.data.extend_from_slice(bytemuck::cast_slice(rows));
        self
    }

    /// An array out of another file, as it lies there.
    pub fn copy(&mut self, name: &str, kind: &str, bytes: &[u8]) -> &mut Self {
        let size = row(kind).unwrap_or(1);
        self.data.resize(self.data.len().next_multiple_of(ALIGN), 0);
        self.entries.insert(name.into(), Entry { at: self.data.len() as u64, count: (bytes.len() / size) as u64, kind: kind.into(), packed: None });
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
        let packed = self.entries.values().any(|it| it.packed.is_some());
        file.write_all(&if packed { PACKED } else { VERSION }.to_le_bytes())?;
        file.write_all(&(json.len() as u64).to_le_bytes())?;
        file.write_all(json)?;
        file.write_all(&vec![0; (16 + json.len()).next_multiple_of(ALIGN) - 16 - json.len()])?;
        file.write_all(&self.data)?;
        Ok(())
    }
}

/// What a file says about itself, without its arrays, and which ones it had.
pub fn bare(from: &Path, to: &Path) -> Result<()> {
    let file = Blobs::open(from)?;
    let mut about = file.header.clone();
    if let Some(about) = about.as_object_mut() {
        about.retain(|key, _| !matches!(key.as_str(), "kind" | "blobs"));
        about.insert("had".into(), file.entries.keys().cloned().collect());
    }
    Writer::default().save(to, file.kind(), &about)
}

/// Writes the same file with its arrays packed, for [`Blobs::open`] to read as before. `level` is that of zstd, up to 22: more takes longer
/// here and not when it is read. What hardly gets smaller stays as it is. Every array is read back before this says that it went well.
pub fn press(from: &Path, to: &Path, level: i32) -> Result<()> {
    let file = Blobs::open(from)?;
    let mut out = Writer::default();
    for (name, entry) in &file.entries {
        let bytes = file.bytes(name)?;
        let row = row(&entry.kind).expect("checked when it was opened");
        match Pieces::pack(bytes, row, entry.kind.starts_with("i16"), level)? {
            Some((pieces, packed)) => {
                out.copy(name, "u8", &packed);
                out.entries.insert(name.clone(), Entry { at: out.entries[name].at, count: entry.count, kind: entry.kind.clone(), packed: Some(pieces) });
            }
            None => {
                out.copy(name, &entry.kind, bytes);
            }
        }
    }
    out.save(to, file.kind(), &file.header)?;
    let made = Blobs::open(to)?;
    for name in file.entries.keys() {
        ensure!(made.bytes(name)? == file.bytes(name)?, "{name} of {} does not come back as it was", from.display());
    }
    Ok(())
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

    #[test]
    fn a_bare_header_still_says_what_there_was() {
        let folder = std::env::temp_dir().join(format!("heaven-bare-{}", std::process::id()));
        let (whole, header) = (folder.join("whole.heav"), folder.join("bare.heav"));
        Writer::default().put("dna", "u8", &[1u8; 5000]).save(&whole, "skin", &Header { name: "Face".into() }).unwrap();
        bare(&whole, &header).unwrap();
        let file = Blobs::open(&header).unwrap();
        assert_eq!((file.kind(), file.header::<Header>().unwrap().name.as_str()), ("skin", "Face"));
        assert!(!file.has("dna") && file.had("dna") && !file.had("covers") && Blobs::open(&whole).unwrap().had("dna"));
        assert!(header.metadata().unwrap().len() < 200);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_pressed_file_reads_the_same_in_any_part() {
        let folder = std::env::temp_dir().join(format!("heaven-press-{}", std::process::id()));
        let (plain, pressed) = (folder.join("plain.heav"), folder.join("pressed.heav"));
        let points: Vec<[f32; 3]> = (0..60_000).map(|it| [it as f32 * 0.01, (it as f32 * 0.001).sin(), 2.0]).collect();
        let flat: Vec<u8> = (0..700_001u32).map(|it| (it / 1000) as u8).collect();
        // Without any order in it, so nothing makes it smaller.
        let mut seed = 0x9e37_79b9_7f4a_7c15u64;
        let mut roll = || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed >> 32) as u32
        };
        let noise: Vec<u32> = (0..50_000).map(|_| roll()).collect();
        let mut out = Writer::default();
        out.put("points", "f32x3", &points).put("flat", "u8", &flat).put("noise", "u32", &noise).put::<u16>("none", "u16", &[]);
        out.save(&plain, "test", &Header { name: "Sample".into() }).unwrap();
        press(&plain, &pressed, 9).unwrap();
        assert!(pressed.metadata().unwrap().len() < plain.metadata().unwrap().len() / 2);
        let blobs = Blobs::open(&pressed).unwrap();
        assert!(blobs.entries["noise"].packed.is_none() && blobs.entries["points"].packed.is_some() && blobs.entries["flat"].packed.is_some());
        assert_eq!((blobs.kind(), blobs.header::<Header>().unwrap().name.as_str()), ("test", "Sample"));
        for range in [0..0, 0..1, 10_900..10_950, 59_999..60_000, 0..60_000] {
            assert_eq!(*blobs.rows::<[f32; 3]>("points", range.clone()).unwrap(), points[range]);
        }
        for range in [131_071..131_073, 5..700_001] {
            let mut got = Vec::new();
            blobs
                .pour("flat", range.clone(), |at, part| {
                    assert_eq!(at, got.len());
                    got.extend_from_slice(part);
                })
                .unwrap();
            assert_eq!(got, flat[range]);
        }
        assert!(blobs.whole.values().all(|it| it.get().is_none()), "parts leave nothing in memory");
        assert_eq!((blobs.size("flat").unwrap(), blobs.get::<u8>("flat").unwrap()), (flat.len(), &flat[..]));
        assert_eq!((blobs.get::<[f32; 3]>("points").unwrap(), blobs.get::<u32>("noise").unwrap()), (&points[..], &noise[..]));
        assert_eq!(*blobs.rows::<u32>("noise", 3..9).unwrap(), noise[3..9]);
        assert!(blobs.get::<u16>("none").unwrap().is_empty() && blobs.rows::<u16>("none", 0..0).unwrap().is_empty());
        assert!(blobs.rows::<[f32; 3]>("points", 59_999..60_001).is_err() && blobs.rows::<u32>("points", 0..1).is_err());
        // One that is cut off says so and gives no noise.
        let bytes = std::fs::read(&pressed).unwrap();
        std::fs::write(&pressed, &bytes[..bytes.len() / 2]).unwrap();
        assert!(Blobs::open(&pressed).is_err());
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn sound_comes_back_to_the_last_bit() {
        let folder = std::env::temp_dir().join(format!("heaven-press-sound-{}", std::process::id()));
        let (plain, pressed) = (folder.join("plain.heav"), folder.join("pressed.heav"));
        let hum = |it: i32, far: f32| ((it as f32 * 0.03 + far).sin() * 9000.0) as i16;
        let soft: Vec<[i16; 2]> = (0..90_001).map(|it| [hum(it, 0.0), hum(it, 0.05)]).collect();
        // As loud as it can be from one sample to the next, so every step goes round.
        let wild: Vec<i16> = (0..70_000).map(|it| [i16::MIN, i16::MAX, 0, -1, 1][it % 5]).collect();
        let mut out = Writer::default();
        out.put("soft", "i16x2", &soft).put("wild", "i16", &wild);
        out.save(&plain, "sound", &Header { name: "Hum".into() }).unwrap();
        press(&plain, &pressed, 9).unwrap();
        let blobs = Blobs::open(&pressed).unwrap();
        assert!(blobs.stored("soft").unwrap().1.len() * 5 < size_of_val(&soft[..]));
        assert_eq!((blobs.get::<[i16; 2]>("soft").unwrap(), blobs.get::<i16>("wild").unwrap()), (&soft[..], &wild[..]));
        assert_eq!(*blobs.rows::<[i16; 2]>("soft", 40_000..70_000).unwrap(), soft[40_000..70_000]);
        // Whatever numbers there are, also when nothing gets smaller.
        for channels in [1, 2, 3] {
            let rows: Vec<u8> = (0..600u32).map(|it| (it.wrapping_mul(2_654_435_761) >> 13) as u8).collect();
            let mut back = vec![0; rows.len()];
            pieces::samples(&pieces::waves(&rows, channels), channels, &mut back);
            assert_eq!(back, rows);
        }
        std::fs::remove_dir_all(folder).unwrap();
    }
}
