//! Recordings on the disk.

use std::{fs::File, io::Write, ops::Range, path::Path, sync::OnceLock};

use anyhow::{Context, Result, ensure};
use heaven_asset::blob::{self, Blobs, Writer};
use memmap2::Mmap;

use super::{RATE, Sample};

/// A recording that stays on the disk and is read where it lies.
pub struct Wave {
    store: Store,
    /// Where the samples lie in the file, or from 0 in one that is packed.
    data: Range<usize>,
    channels: usize,
    /// Bytes of one number.
    width: usize,
    /// See [`Wave::peak`].
    peak: OnceLock<f32>,
}

enum Store {
    Plain(Mmap),
    /// A packed game. Whoever needs a piece first unpacks it, which [`Wave::fetch`] does ahead of the sound card, and then it stays.
    Packed {
        file: Blobs,
        pieces: Vec<OnceLock<Vec<u8>>>,
        long: usize,
    },
}

impl std::fmt::Debug for Wave {
    fn fmt(&self, to: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(to, "{:.2} s in {} channels", self.seconds(), self.channels)
    }
}

impl Wave {
    pub fn open(path: &Path) -> Result<Self> {
        heaven_asset::trail::note(path);
        let file = File::open(path).with_context(|| format!("opening {}", path.display()))?;
        // SAFETY: recordings carry the hash of their content in their name, so nobody writes in one that exists.
        let map = unsafe { Mmap::map(&file)? };
        Self::read(map).with_context(|| path.display().to_string())
    }

    /// The same for one that somebody may write again under this name while it sounds, so all of it is read now.
    pub fn whole(path: &Path) -> Result<Self> {
        let bytes = heaven_asset::trail::read(path).with_context(|| format!("opening {}", path.display()))?;
        let mut map = memmap2::MmapMut::map_anon(bytes.len().max(1))?;
        map[..bytes.len()].copy_from_slice(&bytes);
        Self::read(map.make_read_only()?).with_context(|| path.display().to_string())
    }

    /// One channel that nobody recorded.
    pub fn made(sound: &[f32]) -> Result<Self> {
        let mut map = memmap2::MmapMut::map_anon(2 * sound.len().max(1))?;
        for (to, it) in map.chunks_exact_mut(2).zip(sound) {
            to.copy_from_slice(&((it.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes());
        }
        Ok(Self { data: 0..map.len(), store: Store::Plain(map.make_read_only()?), channels: 1, width: 2, peak: OnceLock::new() })
    }

    /// A sound out of Unreal, as the exporter writes it.
    fn raw(map: Mmap) -> Result<Self> {
        let long = map.get(8..16).map(|it| u64::from_le_bytes(it.try_into().expect("eight bytes")) as usize).context("the file is cut off")?;
        let head: serde_json::Value = serde_json::from_slice(map.get(16..16 + long).context("the file is cut off")?)?;
        let blob = &head["blobs"]["samples"];
        let number = |from: &serde_json::Value| from.as_u64().map(|it| it as usize).context("a sound without its shape");
        let (channels, count, rate) = (number(&head["channels"])?, number(&blob["count"])?, number(&head["rate"])?);
        ensure!(
            rate == RATE as usize && matches!(channels, 1 | 2) && blob["type"] == format!("i16x{channels}"),
            "it needs one or two channels of 16 bits at {RATE} a second"
        );
        if !blob["packed"].is_null() {
            let file = Blobs::parse(map)?;
            let (all, rows) = (file.size("samples")?, file.piece("samples").context("a sound that is packed in no pieces")?);
            ensure!(all > 0, "there is no sound in it");
            let long = rows * channels * 2;
            let pieces = std::iter::repeat_with(OnceLock::new).take(all.div_ceil(long)).collect();
            return Ok(Self { data: 0..all, store: Store::Packed { file, pieces, long }, channels, width: 2, peak: OnceLock::new() });
        }
        let from = (16 + long).next_multiple_of(64) + number(&blob["at"])?;
        ensure!(count > 0 && from + count * channels * 2 <= map.len(), "the file is cut off");
        Ok(Self { data: from..from + count * channels * 2, store: Store::Plain(map), channels, width: 2, peak: OnceLock::new() })
    }

    fn read(map: Mmap) -> Result<Self> {
        if map.starts_with(b"HEAV") {
            return Self::raw(map);
        }
        ensure!(map.len() > 12 && &map[..4] == b"RIFF" && &map[8..12] == b"WAVE", "this is no wav");
        let number = |at: usize| map.get(at..at + 4).map(|it| u32::from_le_bytes([it[0], it[1], it[2], it[3]]) as usize).context("the file is cut off");
        let (mut at, mut shape) = (12, None);
        loop {
            let (name, size, body) = (map.get(at..at + 4).context("there is no sound in it")?, number(at + 4)?, at + 8);
            if name == b"fmt " {
                let (kinds, rate, bits) = (number(body)?, number(body + 4)?, number(body + 12)? >> 16);
                // 65534 says that the kind stands further on, which programs write for 24 bits.
                ensure!(matches!(kinds & 0xffff, 1 | 65534) && rate == RATE as usize, "it needs plain samples at {RATE} a second");
                let channels = kinds >> 16;
                ensure!(matches!(channels, 1 | 2) && matches!(bits, 16 | 24), "{channels} channels of {bits} bits cannot be played");
                shape = Some((channels, bits / 8));
            } else if name == b"data" {
                let (channels, width) = shape.context("the sound comes before its shape")?;
                ensure!(size <= map.len() - body, "the file is cut off");
                let size = size - size % (channels * width);
                ensure!(size > 0, "there is no sound in it");
                return Ok(Self { data: body..body + size, store: Store::Plain(map), channels, width, peak: OnceLock::new() });
            }
            at = body + size + size % 2;
        }
    }

    /// Its length in samples.
    pub fn len(&self) -> i64 {
        (self.data.len() / (self.channels * self.width)) as i64
    }

    pub fn is_empty(&self) -> bool {
        self.data.is_empty()
    }

    /// The bytes behind this one, as far as they lie together.
    fn bytes(&self, at: usize) -> &[u8] {
        match &self.store {
            Store::Plain(map) => &map[self.data.start + at..self.data.end],
            Store::Packed { pieces, long, .. } => &pieces[at / long].get_or_init(|| self.unpack(at / long))[at % long..],
        }
    }

    fn unpack(&self, piece: usize) -> Vec<u8> {
        let Store::Packed { file, long, .. } = &self.store else { return Vec::new() };
        let part = piece * long..((piece + 1) * long).min(self.data.end);
        let mut out = Vec::with_capacity(part.len());
        // Silence is better than nothing at all when a disk goes wrong halfway.
        if let Err(why) = file.pour("samples", part.clone(), |_, part| out.extend_from_slice(part)) {
            eprintln!("{why:#}");
        }
        out.resize(part.len(), 0);
        out
    }

    fn number(&self, index: usize) -> f32 {
        let at = &self.bytes(index * self.width)[..self.width];
        // The highest two bytes, and the lowest one only for how fine it is.
        let high = f32::from(i16::from_le_bytes([at[self.width - 2], at[self.width - 1]]));
        (if self.width == 3 { high + f32::from(at[0]) / 256.0 } else { high }) / 32768.0
    }

    /// One sample, and silence outside of it. One channel is in the middle, as loud as it was.
    pub fn at(&self, index: i64) -> Sample {
        if !(0..self.len()).contains(&index) {
            return [0.0; 2];
        }
        let index = index as usize * self.channels;
        if self.channels == 2 { [self.number(index), self.number(index + 1)] } else { [self.number(index) * std::f32::consts::FRAC_1_SQRT_2; 2] }
    }

    /// The same as one channel, at its own strength.
    pub fn mono(&self, index: i64) -> f32 {
        if !(0..self.len()).contains(&index) {
            return 0.0;
        }
        let index = index as usize * self.channels;
        if self.channels == 2 { (self.number(index) + self.number(index + 1)) / 2.0 } else { self.number(index) }
    }

    /// The strongest sample of it. The first call reads all of it, and the others only this number.
    pub fn peak(&self) -> f32 {
        *self.peak.get_or_init(|| (0..self.data.len() / self.width).map(|it| self.number(it).abs()).fold(0.0, f32::max))
    }

    pub fn seconds(&self) -> f64 {
        self.len() as f64 / f64::from(RATE)
    }

    /// Brings these samples from the disk now.
    pub fn fetch(&self, samples: Range<i64>) {
        let one = self.channels * self.width;
        let clamp = |it: i64| it.clamp(0, self.len()) as usize * one;
        let bytes = clamp(samples.start)..clamp(samples.end);
        let map = match &self.store {
            Store::Plain(map) => map,
            Store::Packed { long, .. } => {
                (bytes.start / long..bytes.end.div_ceil(*long)).for_each(|it| _ = self.bytes(it * long));
                return;
            }
        };
        let bytes = self.data.start + bytes.start..self.data.start + bytes.end;
        // Only advice, so nothing is lost when the system does not take it.
        #[cfg(unix)]
        map.advise_range(memmap2::Advice::WillNeed, bytes.start, bytes.len()).ok();
        for page in map[bytes].iter().step_by(4096) {
            std::hint::black_box(*page);
        }
    }
}

/// Writes a recording again without loss in much less room, for a game that somebody carries along. [`Wave::open`] reads it under any name.
/// Says false and writes nothing for one with more than 16 bits. `level` as in [`blob::press`].
pub fn press(from: &Path, to: &Path, level: i32) -> Result<bool> {
    let wave = Wave::open(from)?;
    let Store::Plain(map) = &wave.store else { return Ok(false) };
    if wave.width != 2 {
        return Ok(false);
    }
    let mut out = Writer::default();
    out.copy("samples", &format!("i16x{}", wave.channels), &map[wave.data.clone()]);
    // The same folder as where it goes, so nothing of it stays elsewhere when this breaks off.
    let plain = to.with_extension("plain");
    out.save(&plain, "sound", &serde_json::json!({ "channels": wave.channels, "rate": RATE }))?;
    let made = blob::press(&plain, to, level);
    std::fs::remove_file(&plain)?;
    made.map(|()| true)
}

/// Writes a wav of 16 bits.
pub fn write(path: &Path, sound: &[Sample]) -> Result<()> {
    let size = size_of_val(sound) / 2;
    let mut out = Vec::with_capacity(44 + size);
    out.extend(b"RIFF");
    out.extend((36 + size as u32).to_le_bytes());
    out.extend(b"WAVEfmt ");
    for number in [16, 1 | 2 << 16, RATE, RATE * 4, 4 | 16 << 16] {
        out.extend(number.to_le_bytes());
    }
    out.extend(b"data");
    out.extend((size as u32).to_le_bytes());
    out.extend(sound.iter().flatten().flat_map(|it| ((it.clamp(-1.0, 1.0) * 32767.0).round() as i16).to_le_bytes()));
    File::create(path).and_then(|mut file| file.write_all(&out)).with_context(|| format!("writing {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_peak_is_worked_out_once_and_not_before_somebody_asks() {
        let path = std::env::temp_dir().join(format!("heaven-peak-{}.wav", std::process::id()));
        write(&path, &[[0.1, -0.2], [0.25, -0.5], [0.0, 0.3]]).unwrap();
        let waves = [Wave::open(&path).unwrap(), Wave::whole(&path).unwrap(), Wave::made(&[0.1, -0.5, 0.3]).unwrap()];
        std::fs::remove_file(&path).unwrap();
        for mut wave in waves {
            assert_eq!(wave.peak.get(), None, "nothing is read from the disk for it early");
            assert!((wave.peak() - 0.5).abs() < 1e-4);
            // Another scan would find the samples again, and not this.
            wave.peak = OnceLock::from(0.125);
            assert_eq!(wave.peak(), 0.125);
        }
    }

    #[test]
    fn a_pressed_recording_sounds_the_same() {
        let folder = std::env::temp_dir().join(format!("heaven-press-wave-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        let (plain, pressed) = (folder.join("Hum.wav"), folder.join("game/Hum.wav"));
        let sound: Vec<Sample> = (0..100_000).map(|it| [(it as f32 * 0.02).sin() * 0.5, (it as f32 * 0.021).sin() * 0.3]).collect();
        write(&plain, &sound).unwrap();
        assert!(press(&plain, &pressed, 9).unwrap());
        assert_eq!(std::fs::read_dir(folder.join("game")).unwrap().count(), 1, "nothing stays beside it");
        assert!(pressed.metadata().unwrap().len() * 4 < plain.metadata().unwrap().len());
        for (was, is) in [(Wave::open(&plain), Wave::open(&pressed)), (Wave::whole(&plain), Wave::whole(&pressed))] {
            let (was, is) = (was.unwrap(), is.unwrap());
            assert_eq!((was.len(), was.channels), (is.len(), is.channels));
            let ready = |it: &Wave| if let Store::Packed { pieces, .. } = &it.store { pieces.iter().filter(|it| it.get().is_some()).count() } else { 0 };
            is.fetch(40_000..50_000);
            assert_eq!(ready(&is), 1, "only what is asked for");
            is.fetch(0..0);
            assert!((-1..=was.len()).all(|it| was.at(it) == is.at(it) && was.mono(it) == is.mono(it)));
            assert_eq!(was.peak(), is.peak());
        }
        std::fs::remove_dir_all(folder).unwrap();
    }
}
