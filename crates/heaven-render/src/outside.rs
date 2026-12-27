//! Time, weather and cloud motion. The renderer skips this pass when [`crate::Frame::outside`] is empty.
//! The shared structure must match `shaders/outside.slang`.

use std::sync::Arc;

use anyhow::Result;
use ash::vk;
use bytemuck::{Pod, Zeroable};
use glam::{Vec2, Vec3};
use heaven_gpu::{Cmd, Compute, Gpu, Image, ImageKind, Shaders};

/// Around and up.
const SIZE: [u32; 2] = [1536, 512];
/// So many pictures go by before the sky is new.
const SLICES: u32 = 16;
/// What the pass that looks around counts when nothing is in the way.
const OPEN: f32 = 64.0 * 256.0 * 0.61;
/// Metres from a lamp to what it lights in a room of a usual size.
const ACROSS: f32 = 3.0;
/// Seconds in which an eye gets used to another light.
const GETS_USED: f32 = 0.9;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Outside {
    /// Towards the sun or the moon, whichever shines on the clouds, and its light.
    pub toward: Vec3,
    pub light: Vec3,
    /// Blend weight of the dynamic sky over the static dome.
    pub share: f32,
    /// How closed the clouds are, from 0 to 1.
    pub cover: f32,
    /// The open sky overhead and low down.
    pub zenith: Vec3,
    pub horizon: Vec3,
    pub stars: f32,
    pub moon_way: Vec3,
    pub moon: f32,
    /// All of these in the units of a place.
    pub scale: f32,
    /// How far the wind went, in metres.
    pub blown: Vec2,
    pub rain: f32,
    pub wet: f32,
    pub pools: f32,
    /// Which share of the lamps that go by the clock burns, and of the windows.
    pub lamps: f32,
    pub windows: f32,
    /// Stops that the picture gets darker for somebody who stands under the open sky.
    pub stops: f32,
    /// How much of its light the sky itself shows, as behind a filter that lets a street under it be seen.
    pub filter: f32,
    /// 0 in the night and 1 by day.
    pub day: f32,
    /// How many answers the memory of bounced light keeps. Fewer follow a clock that hurries.
    pub patience: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Pod, Zeroable)]
struct Row {
    toward: [f32; 3],
    share: f32,
    light: [f32; 3],
    cover: f32,
    zenith: [f32; 3],
    stars: f32,
    horizon: [f32; 3],
    scale: f32,
    moon_way: [f32; 3],
    moon: f32,
    blown: [f32; 2],
    rain: f32,
    wet: f32,
    pools: f32,
    lamps: f32,
    windows: f32,
    patience: f32,
    sky_old: u32,
    sky_new: u32,
    sky_out: u32,
    turn: f32,
    billows: u32,
    slice: u32,
    slices: u32,
    size: [u32; 2],
    filter: f32,
    open: u64,
    pale: f32,
    spare: f32,
}

struct Passes {
    paint: Arc<Compute>,
    around: Arc<Compute>,
}

#[derive(Default)]
pub(crate) struct Skies {
    passes: Option<Passes>,
    /// The two that are seen, and the one that is being made.
    skies: Option<[Image; 3]>,
    slice: u32,
    /// Nothing in them is worth looking at yet.
    empty: bool,
    /// The newest is the only one so far.
    alone: bool,
    /// What the wind was at when this picture of the sky was begun, so that all of it fits together.
    begun: Option<Outside>,
    /// How open it is around the eye, from 0 to 1, as it was seen last and as the eye got used to it.
    seen: f32,
    used: f32,
}

pub(crate) struct Ready {
    pub at: u64,
    whole: bool,
}

impl Skies {
    /// `fresh` begins anew after a cut, and `open` is where to count.
    pub fn ready(&mut self, cmd: &mut Cmd, shaders: &mut Shaders, outside: Option<&Outside>, billows: u32, open: u64, fresh: bool) -> Result<Option<Ready>> {
        let Some(it) = outside else {
            // The next one begins with an empty sky.
            self.empty = true;
            return Ok(None);
        };
        if self.passes.is_none() {
            self.passes = Some(passes(cmd.gpu, shaders)?);
        }
        if self.skies.is_none() {
            let mut one = || cmd.image("sky", ImageKind::work(vk::Format::R16G16B16A16_SFLOAT, SIZE[0], SIZE[1]));
            self.skies = Some([one()?, one()?, one()?]);
            self.empty = true;
        }
        let whole = fresh || self.empty;
        let mut rotated = false;
        let skies = self.skies.as_mut().expect("just made");
        if whole {
            (self.slice, self.begun, self.empty, self.alone) = (0, Some(*it), false, true);
        } else if self.slice == 0 {
            // The one that was made is the newest now, and the oldest gets made again.
            skies.rotate_left(1);
            self.begun = Some(*it);
            rotated = true;
        }
        let drawn = self.begun.unwrap_or(*it);
        let row = Row {
            toward: drawn.toward.normalize_or(Vec3::Z).to_array(),
            share: it.share,
            light: drawn.light.to_array(),
            cover: drawn.cover,
            zenith: drawn.zenith.to_array(),
            stars: it.stars,
            horizon: drawn.horizon.to_array(),
            scale: it.scale,
            moon_way: it.moon_way.normalize_or(Vec3::Z).to_array(),
            moon: it.moon,
            blown: drawn.blown.to_array(),
            rain: it.rain,
            wet: it.wet,
            pools: it.pools,
            lamps: it.lamps,
            windows: it.windows,
            patience: it.patience,
            sky_old: skies[if whole {
                2
            } else if self.alone {
                1
            } else {
                0
            }]
            .sampled,
            sky_new: skies[if whole { 2 } else { 1 }].sampled,
            sky_out: skies[2].storage[0],
            turn: self.slice as f32 / SLICES as f32,
            billows,
            slice: self.slice,
            slices: SLICES,
            size: SIZE,
            filter: it.filter,
            open,
            // Indoor scenes keep their staged lighting.
            pale: it.day * self.used,
            spare: 0.0,
        };
        if !whole {
            self.slice = (self.slice + 1) % SLICES;
            // By now there are two of them.
            self.alone &= rotated || self.slice != 0;
        }
        Ok(Some(Ready { at: cmd.give(&[row])?, whole }))
    }

    /// Before anybody looks at the sky, and after rays know what stands where.
    pub fn paint(&self, cmd: &mut Cmd, frame: u64, ready: &Ready, counts: bool) {
        let Some(passes) = &self.passes else { return };
        if ready.whole {
            // All of it at once: the first slice reaches down over the others.
            cmd.pixels(&passes.paint, &frame, SIZE[0], SIZE[1]);
        } else {
            cmd.pixels(&passes.paint, &frame, SIZE[0], SIZE[1] / SLICES);
        }
        if counts {
            cmd.compute(&passes.around, &frame, [1, 1, 1]);
        }
        cmd.after();
    }

    /// Nobody asked for a sky in a long time, so its pictures may go.
    pub fn rest(&mut self) {
        (self.skies, self.empty) = (None, true);
    }

    /// What the card counted.
    pub fn saw(&mut self, count: u32) {
        self.seen = (count as f32 / OPEN).clamp(0.0, 1.0);
    }

    /// How much light of the sky reaches the eye, as the power of a lamp that gives as much from across a room. Behind closed walls there is
    /// none, whatever the hour is.
    pub fn gives(&self, outside: Option<&Outside>) -> f32 {
        outside.map_or(0.0, |it| it.zenith.max(it.horizon).max_element() * it.scale * it.share * std::f32::consts::PI * self.seen * ACROSS * ACROSS)
    }

    /// How many times darker the picture gets for an eye that got used to what it sees.
    pub fn dims(&mut self, outside: Option<&Outside>, seconds: f32, fresh: bool) -> f32 {
        let Some(it) = outside else { return 1.0 };
        // Half of the sky is what one sees from under an arch. There the eye is halfway, and in a room with a window it nearly does not
        // know that it is day.
        let t = ((self.seen - 0.1) / 0.8).clamp(0.0, 1.0);
        let wanted = t * t * (3.0 - 2.0 * t);
        self.used = if fresh { wanted } else { self.used + (wanted - self.used) * (1.0 - (-seconds / GETS_USED).exp()) };
        (it.stops * self.used).exp2()
    }

    pub fn pack(&mut self, gpu: &Gpu, shaders: &mut Shaders) -> Result<()> {
        if self.passes.is_none() {
            self.passes = Some(passes(gpu, shaders)?);
        }
        Ok(())
    }
}

fn passes(gpu: &Gpu, shaders: &mut Shaders) -> Result<Passes> {
    shaders.warm(&[("sky.slang", "paint", &[]), ("sky.slang", "around", &[])]);
    Ok(Passes { paint: shaders.compute(gpu, "sky.slang", "paint", &[])?, around: shaders.compute(gpu, "sky.slang", "around", &[])? })
}
