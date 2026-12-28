//! Textures as wide as the pictures ask for. Every one begins small, and other threads fetch the rest.

use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        mpsc::{Receiver, Sender, channel},
    },
};

use anyhow::{Context, Result};
use heaven_asset::blob::Blobs;
use heaven_gpu::{Cmd, Gpu, Image};

use crate::shape::{Cargo, wide};

/// Everything has at least this much at initial load, so that close views begin sharp.
pub(crate) const BASE: u32 = 1024;
/// Somebody who comes from far has this at first, and a picture that needs more asks for it.
pub(crate) const FROM_FAR: u32 = 512;
/// Nothing gets coarser than this because nobody looks at it. A quick turn is over in nine pictures, and less showed on a
/// glove and on a face for sixteen.
const FLOOR: u32 = 1024;
/// Except on somebody so far away that even a straight look at her asks for less. Then it is as wide as that look needs, and never
/// less than this.
const LEAST: u32 = 128;
/// So many pictures nobody needed a wide one before it goes, also after a cut: a scene cuts back, and the widest are 21 MB each.
const PATIENCE: u64 = 240;
/// Bytes of textures that may land in one picture during normal walking, so turns sharpen within a couple frames.
const BYTES_A_PICTURE: u64 = 8 << 20;
const THREADS: usize = 2;
/// So many pictures without asking for anything wider after the card was full.
pub(crate) const REST: u64 = 180;

struct Sheet {
    file: Arc<Blobs>,
    sizes: Vec<(u32, u32)>,
    /// The finest mip allowed, the coarsest mip we will drop to, and the one currently on the card.
    finest: usize,
    floor: usize,
    now: usize,
    travels: bool,
    /// The finest that was asked for since `asked`.
    lately: usize,
    asked: u64,
    /// The picture that got it. What earlier ones wrote was about another texture.
    since: u64,
    /// Metres that it covers from side to side on whoever wears it. 0 for what belongs to a place.
    span: f32,
    /// The same for each metre that she is away, for the nearest of them. 0 when nobody in the picture wears it.
    near: f32,
}

impl Sheet {
    /// The mip that a look straight at it would ask for, from here and with no wall in between. `spread` is how much a pixel covers a
    /// metre away, and `hides` is how near somebody may be who is left out of the picture.
    fn floor(&self, spread: f32, hides: f32) -> usize {
        let here = self.near > 0.0;
        if self.span == 0.0 || self.span == f32::MAX || !here && hides == 0.0 {
            return self.floor;
        }
        let asks = if here { self.near } else { self.span / hides } / spread;
        let floor = self.sizes.iter().rposition(|(w, h)| *w.min(h) as f32 >= asks.max(LEAST as f32)).unwrap_or(0).max(self.floor);
        // Nothing comes for somebody who is not there.
        if here { floor } else { floor.max(self.now) }
    }
}

pub(crate) struct Sharpener {
    sheets: HashMap<String, Sheet>,
    ask: Sender<(Arc<Blobs>, String, usize)>,
    /// Without the cargo when the card has no room for it.
    come: Receiver<(String, usize, Result<Cargo>)>,
    travelling: usize,
    /// The first picture that may ask for something wider again.
    rests: u64,
}

impl Sharpener {
    pub fn new(gpu: &Gpu) -> Result<Self> {
        let (ask, asked) = channel::<(Arc<Blobs>, String, usize)>();
        let (done, come) = channel();
        let asked = Arc::new(Mutex::new(asked));
        for _ in 0..THREADS {
            let (asked, done, maker) = (asked.clone(), done.clone(), gpu.maker());
            std::thread::Builder::new().name("textures".into()).spawn(move || {
                loop {
                    let next = asked.lock().map(|it| it.recv());
                    let Ok(Ok((file, name, mip))) = next else { return };
                    let cargo = Cargo::new(&maker, &name, &file, mip as u32).and_then(|mut it| it.fill(&file).map(|()| it));
                    if done.send((name, mip, cargo)).is_err() {
                        return;
                    }
                }
            })?;
        }
        Ok(Self { sheets: HashMap::new(), ask, come, travelling: 0, rests: 0 })
    }

    /// Remember where a texture comes from, and say how wide it begins.
    pub fn add(&mut self, name: &str, file: Arc<Blobs>, most: u32, least: u32, number: u64) -> Result<u32> {
        let sizes = wide(&file.header()?);
        let first = |most: u32| sizes.iter().position(|(w, h)| *w.max(h) <= most).unwrap_or(sizes.len().saturating_sub(1));
        let finest = first(most);
        let initial = first(most.min(least));
        let floor = first(most.min(FLOOR)).max(initial);
        self.sheets.insert(
            name.into(),
            Sheet { file, sizes, finest, floor, now: initial, travels: false, lately: initial, asked: number, since: number, span: 0.0, near: 0.0 },
        );
        Ok(most.min(least))
    }

    pub fn forget(&mut self, name: &str) {
        self.sheets.remove(name);
    }

    /// From here on [`Sharpener::worn`] says again who is how near.
    pub fn look_round(&mut self) {
        self.sheets.values_mut().for_each(|it| it.near = 0.0);
    }

    /// Somebody at this distance wears it, and it covers `span` metres on her. Infinitely far for clothes that nobody was seen in yet.
    pub fn worn(&mut self, name: &str, span: f32, far: f32) {
        if let Some(it) = self.sheets.get_mut(name).filter(|it| it.span < f32::MAX) {
            (it.span, it.near) = (it.span.max(span), it.near.max(span / far));
        }
    }

    /// It is on something else than a person, so nobody knows how it lies there.
    pub fn stays(&mut self, name: &str) {
        if let Some(it) = self.sheets.get_mut(name) {
            it.span = f32::MAX;
        }
    }

    /// Send for what the picture with this number asked. `whole` says which textures always have to be there in full.
    pub fn follow(
        &mut self,
        number: u64,
        wishes: &[u32],
        images: &HashMap<String, Arc<Image>>,
        whole: impl Fn(&str) -> bool,
        spread: f32,
        hides: f32,
    ) -> Result<()> {
        for (name, it) in &mut self.sheets {
            let Some(image) = images.get(name).filter(|_| it.since < number && !it.travels) else { continue };
            let wish = wishes.get(image.sampled as usize).copied().unwrap_or(0);
            // A look reads it in another way than it was laid on, such as wider than once.
            if it.span < f32::MAX && it.near > 0.0 && wish as f32 > 1.2 * it.near / spread {
                it.span = f32::MAX;
            }
            let floor = it.floor(spread, hides);
            let wanted = if whole(name) {
                it.finest
            } else if wish == 0 {
                floor
            } else {
                it.sizes.iter().rposition(|(w, h)| *w.min(h) >= wish).unwrap_or(0).clamp(it.finest, floor)
            };
            it.lately = it.lately.min(wanted);
            let next = if wanted < it.now {
                if number < self.rests {
                    continue;
                }
                wanted
            } else if it.asked + PATIENCE < number {
                it.asked = number;
                let lately = std::mem::replace(&mut it.lately, floor);
                if lately <= it.now {
                    continue;
                }
                lately
            } else {
                continue;
            };
            it.travels = true;
            self.travelling += 1;
            self.ask.send((it.file.clone(), name.clone(), next)).ok().context("nobody fetches textures any more")?;
        }
        Ok(())
    }

    /// Take in what was fetched, up to a per-frame byte budget, or with `patient` all that are on their way.
    /// Gives back the names that stand for another picture now.
    pub fn arrive(&mut self, cmd: &Cmd, number: u64, patient: bool, images: &mut HashMap<String, Arc<Image>>) -> Result<Vec<String>> {
        let mut new = Vec::new();
        let mut bytes = 0u64;
        while self.travelling > 0 {
            let parcel = if patient { Some(self.come.recv()?) } else { self.come.try_recv().ok() };
            let Some(parcel) = parcel else { break };
            self.travelling -= 1;
            let (name, mip, cargo) = parcel;
            let Some(it) = self.sheets.get_mut(&name) else { continue };
            // Without room it stays as it is.
            let Ok(cargo) = cargo else {
                (it.travels, it.since) = (false, number);
                self.rests = number + REST;
                continue;
            };
            bytes += cargo.bytes();
            cargo.load(cmd);
            (it.now, it.travels, it.since, it.asked, it.lately) = (mip, false, number, number, usize::MAX);
            images.insert(name.clone(), cargo.image);
            new.push(name);
            if !patient && bytes >= BYTES_A_PICTURE {
                break;
            }
        }
        Ok(new)
    }
}
