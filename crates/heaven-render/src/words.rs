//! Words and signs over the finished picture, always at the full size of the screen.
//!
//! [`Fonts`] says how wide something is and needs no card, so whoever makes up the screen can try it out anywhere. What has
//! to be drawn is plain data: a list of [`Stroke`]s, the first one at the bottom.

use std::{collections::HashMap, sync::Arc};

use anyhow::{Context, Result, ensure};
use ash::vk;
use glam::{Affine2, Mat2, Vec2, vec2};
pub use heaven_asset::ui::{
    Blending, Border, Canvas, Clip, DARK, Eyes, Fill, FontId, Fonts, Glyph, Gradient, Hand, ImageId, Ink, Line, Mix, Part, PassId, Photo, Picture, Place, Rect,
    Row, Sign, Stroke,
};
use heaven_gpu::{Blend, Buffer, Cmd, Compute, Gpu, Image, ImageKind, Mips, Raster, RasterState, Reach, Shaders, Target};
use swash::{
    FontRef,
    scale::{Render, ScaleContext, Source},
    zeno::{Format, Vector},
};

fn font(bytes: &[u8]) -> Option<FontRef<'_>> {
    FontRef::from_index(bytes, 0)
}

/// A letter of one size. It is made four times, each a quarter of a pixel further.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Letter {
    font: FontId,
    id: u16,
    em: u32,
    quarter: u8,
}

/// Where it lies in a picture with letters.
#[derive(Clone, Copy, Default)]
struct Kept {
    page: usize,
    at: Vec2,
    size: Vec2,
    /// From the pen to its upper left corner.
    off: Vec2,
}

/// One picture full of letters, in rows.
struct Page {
    image: Image,
    /// Where the next letter goes, and how high the row is that it stands in.
    pen: [u32; 2],
    high: u32,
    /// The last time that something of it was drawn.
    last: u64,
}

impl Page {
    fn room(&mut self, [wide, high]: [u32; 2]) -> Option<[u32; 2]> {
        let side = [self.image.width(), self.image.height()];
        let (mut pen, mut row) = (self.pen, self.high);
        if pen[0] + wide > side[0] {
            (pen, row) = ([0, pen[1] + row], 0);
        }
        if pen[0] + wide > side[0] || pen[1] + high > side[1] {
            return None;
        }
        (self.pen, self.high) = ([pen[0] + wide, pen[1]], row.max(high));
        Some(pen)
    }
}

/// The kinds of shaders/stroke.slang.
#[repr(u32)]
#[derive(Clone, Copy)]
enum Kind {
    Letter,
    Plain,
    Shade,
    Fade,
    Edge,
    Body,
    Shadow,
    Sign,
    Photo,
    Card,
    Gradient,
    Image,
    Own,
}

/// The structs of shaders/stroke.slang, byte for byte.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Mark {
    low: Vec2,
    high: Vec2,
    from: Vec2,
    to: Vec2,
    ink: Ink,
    about: [f32; 4],
    turn: [f32; 4],
    step: Vec2,
    kind: u32,
    picture: u32,
    clip: u32,
    first: u32,
    count: u32,
    mix: u32,
    wide: f32,
    angle: f32,
    share: f32,
    spare: u32,
    border: Ink,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct ClipRow {
    low: Vec2,
    high: Vec2,
    radii: [f32; 4],
    back: [f32; 4],
    off: Vec2,
    outer: u32,
    spare: u32,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Stop {
    ink: Ink,
    at: f32,
    spare: [f32; 3],
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Push {
    marks: u64,
    clips: u64,
    stops: u64,
    data: u64,
    pictures: [u32; 4],
    size: [f32; 2],
    light: u32,
    first: u32,
}

// Slang uses scalar layout. Keep the array strides and the push constant range in sync with stroke.slang.
const _: () = {
    assert!(size_of::<Mark>() == 144);
    assert!(size_of::<ClipRow>() == 64);
    assert!(size_of::<Stop>() == 32);
    assert!(size_of::<Push>() == 64);
};

/// Which marks go together, and with which shader. None is our own.
struct Run {
    pass: Option<PassId>,
    first: u32,
    count: u32,
    data: u64,
    pictures: [u32; 4],
}

/// How the group stands in which a stroke is.
#[derive(Clone, Copy)]
struct Stand {
    target: u32,
    turn: Affine2,
    share: f32,
    clip: u32,
}

const NONE: u32 = u32::MAX;
/// The side of a picture with letters. One letter that is larger gets a picture of its own size.
const SIDE: u32 = 2048;
/// So many of them before letters that were not drawn for a while make room. More only when one picture needs them all.
const PAGES: usize = 6;
/// Empty pixels around a letter, because its shadow is read between pixels.
const AROUND: u32 = 2;
/// Room around a coffin for its shadow, as a share of its height.
const ROOM: f32 = 0.3;
/// The soft shadow of letters is many faint copies around them: tight and dark for a white shelf, and wide for a busy one.
/// How far they are in ems, and how dark each one is.
const RINGS: [(f32, f32); 3] = [(0.11, 0.06), (0.055, 0.16), (0.025, 0.2)];
const COPIES: usize = 8;
/// A picture that is drawn as light keeps the numbers of a screen, so that eight bits are enough for it.
const LIGHT: vk::Format = vk::Format::R8G8B8A8_SRGB;

/// A shader in both ways of blending, in the order of [`Blending`].
type Both = [Arc<Raster>; 2];

fn both(gpu: &Gpu, shaders: &mut Shaders, file: &str) -> Result<Both> {
    let mut one = |format| {
        let state = RasterState { colours: vec![format], blend: Blend::Over, depth_write: false, ..RasterState::default() };
        shaders.raster(gpu, file, &[], state)
    };
    Ok([one(vk::Format::R8G8B8A8_UNORM)?, one(LIGHT)?])
}

/// A single, tightly packed plane. NV12 uses R8 at full size and Rg8 at half size.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Plane {
    R8,
    Rg8,
    R16Uint,
    Rgba8Srgb,
}

struct Upload {
    bytes: usize,
    pending: Vec<u8>,
}

/// The part of the renderer that writes.
pub(crate) struct Writer {
    fonts: Fonts,
    scale: ScaleContext,
    write: Both,
    passes: Vec<(String, Both)>,
    look: Arc<Compute>,
    pages: Vec<Page>,
    kept: HashMap<Letter, Kept>,
    /// How many times something was drawn.
    turn: u64,
    images: HashMap<ImageId, Arc<Image>>,
    uploads: HashMap<ImageId, Upload>,
    /// The number of the next one.
    next: u32,
    /// Pictures that still have to go to the card, and those that are only made.
    waiting: HashMap<ImageId, Option<(Buffer, Vec<u64>)>>,
    /// The picture before the eyelids.
    under: Option<Image>,
    /// The photo that was drawn last.
    photo: Option<(Arc<Photo>, Image)>,
    marks: Vec<Mark>,
    clips: Vec<ClipRow>,
    stops: Vec<Stop>,
    runs: Vec<Run>,
}

impl Writer {
    pub fn clear(&mut self) {
        self.pages.clear();
        self.kept.clear();
        self.turn = 0;
        self.images.clear();
        self.uploads.clear();
        self.next = 0;
        self.waiting.clear();
        self.under = None;
        self.photo = None;
        self.marks.clear();
        self.clips.clear();
        self.stops.clear();
        self.runs.clear();
    }

    pub fn new(gpu: &mut Gpu, shaders: &mut Shaders, fonts: Fonts) -> Result<Self> {
        Ok(Self {
            fonts,
            scale: ScaleContext::new(),
            write: both(gpu, shaders, "words.slang")?,
            passes: Vec::new(),
            look: shaders.compute(gpu, "eyes.slang", "eyes", &[])?,
            pages: Vec::new(),
            kept: HashMap::new(),
            turn: 0,
            images: HashMap::new(),
            uploads: HashMap::new(),
            next: 0,
            waiting: HashMap::new(),
            under: None,
            photo: None,
            marks: Vec::new(),
            clips: Vec::new(),
            stops: Vec::new(),
            runs: Vec::new(),
        })
    }

    /// Take over fonts from whoever lays out the words.
    pub fn wear(&mut self, fonts: Fonts) {
        if !fonts.follows(&self.fonts) {
            self.kept.clear();
            self.pages.clear();
        }
        self.fonts = fonts;
    }

    pub fn pass(&mut self, gpu: &Gpu, shaders: &mut Shaders, file: &str) -> Result<PassId> {
        if let Some(index) = self.passes.iter().position(|(name, _)| name == file) {
            return Ok(PassId(index as u32));
        }
        self.passes.push((file.into(), both(gpu, shaders, file)?));
        Ok(PassId(self.passes.len() as u32 - 1))
    }

    fn enter(&mut self, image: Image, filled: Option<(Buffer, Vec<u64>)>) -> Result<ImageId> {
        let id = ImageId(self.next);
        self.next = self.next.checked_add(1).context("out of picture ids")?;
        self.images.insert(id, Arc::new(image));
        self.waiting.insert(id, filled);
        Ok(id)
    }

    pub fn image(&mut self, gpu: &Gpu, picture: &Picture) -> Result<ImageId> {
        let kind = ImageKind::texture(LIGHT, picture.size()[0], picture.size()[1], picture.mips().len() as u32);
        let image = gpu.blank("a picture for strokes", kind)?;
        let size: usize = picture.mips().iter().map(Vec::len).sum();
        let mut cargo = gpu.buffer("a picture for strokes", size as u64, Reach::Travel)?;
        let (mut at, mut starts) = (0, Vec::new());
        for mip in picture.mips() {
            cargo.write(at, mip);
            starts.push(at as u64);
            at += mip.len();
        }
        self.enter(image, Some((cargo, starts)))
    }

    pub fn canvas(&mut self, gpu: &Gpu, size: [u32; 2]) -> Result<ImageId> {
        ensure!(!size.contains(&0), "empty canvas");
        let kind = ImageKind { format: LIGHT, size: [size[0], size[1], 1], mips: Mips::All, written: false, drawn: true };
        let image = gpu.blank("a canvas", kind)?;
        self.enter(image, None)
    }

    pub fn plane(&mut self, gpu: &Gpu, [w, h]: [u32; 2], plane: Plane) -> Result<ImageId> {
        use vk::Format as F;
        let (format, stride) = match plane {
            Plane::R8 => (F::R8_UNORM, 1),
            Plane::Rg8 => (F::R8G8_UNORM, 2),
            Plane::R16Uint => (F::R16_UINT, 2),
            Plane::Rgba8Srgb => (LIGHT, 4),
        };
        ensure!(w > 0 && h > 0, "empty plane");
        let bytes = (w as usize).checked_mul(h as usize).and_then(|n| n.checked_mul(stride)).context("plane too large")?;
        let image = gpu.blank("streaming plane", ImageKind::texture(format, w, h, 1))?;
        let id = self.enter(image, None)?;
        self.uploads.insert(id, Upload { bytes, pending: Vec::with_capacity(bytes) });
        Ok(id)
    }

    pub fn update_texture(&mut self, id: ImageId, texels: &[u8]) -> Result<()> {
        let upload = self.uploads.get_mut(&id).context("not a streaming plane")?;
        ensure!(texels.len() == upload.bytes, "expected {} bytes for the plane, got {}", upload.bytes, texels.len());
        upload.pending.clear();
        upload.pending.extend_from_slice(texels);
        Ok(())
    }

    pub fn drop_image(&mut self, id: ImageId) {
        self.uploads.remove(&id);
        self.waiting.remove(&id);
        self.images.remove(&id);
    }

    pub fn found(&self, id: ImageId) -> Option<&Arc<Image>> {
        self.images.get(&id)
    }

    pub fn canvas_image(&self, id: ImageId) -> Result<&Arc<Image>> {
        self.found(id).filter(|it| it.kind.drawn).context("not a live canvas")
    }

    /// Pictures that are new go over with the commands that are being written.
    pub fn arrive(&mut self, cmd: &mut Cmd) -> Result<()> {
        let new = !self.waiting.is_empty();
        for (id, filled) in self.waiting.drain() {
            let image = &self.images[&id];
            cmd.ready(image);
            match filled {
                Some((cargo, starts)) => starts.iter().zip(0..).for_each(|(at, mip)| cmd.load(&cargo, *at, image, mip)),
                None => cmd.clear(image, [0.0; 4]),
            }
        }
        if new {
            cmd.after();
        }
        let mut changed = false;
        for (id, upload) in &mut self.uploads {
            if !upload.pending.is_empty() {
                let image = &self.images[id];
                cmd.load_part(&upload.pending, image, [0, 0], [image.width(), image.height()])?;
                upload.pending.clear();
                changed = true;
            }
        }
        if changed {
            cmd.after();
        }
        Ok(())
    }

    /// Over the finished picture `out`.
    pub fn draw(&mut self, cmd: &mut Cmd, out: &Image, strokes: &[Stroke], blending: Blending) -> Result<()> {
        self.write(cmd, out, strokes, blending, None)
    }

    /// Into a picture of its own, with nothing behind it.
    pub fn draw_canvas(&mut self, cmd: &mut Cmd, id: ImageId, strokes: &[Stroke]) -> Result<()> {
        let image = self.canvas_image(id)?.clone();
        self.write(cmd, &image, strokes, Blending::Light, Some([0.0; 4]))?;
        cmd.smaller(&image);
        Ok(())
    }

    fn write(&mut self, cmd: &mut Cmd, out: &Image, strokes: &[Stroke], blending: Blending, clear: Option<[f32; 4]>) -> Result<()> {
        // Release extra pages after a draw that no longer needs them. Image retirement
        // keeps their descriptors alive through already recorded draws in the same submission.
        if self.pages.len() > PAGES && self.pages[PAGES..].iter().all(|page| page.last < self.turn) {
            self.pages.truncate(PAGES);
            self.kept.retain(|_, it| it.page < PAGES);
        }
        self.turn += 1;
        (self.marks.clear(), self.clips.clear(), self.stops.clear(), self.runs.clear());
        self.strokes(cmd, strokes, Stand { target: out.sampled, turn: Affine2::IDENTITY, share: 1.0, clip: NONE })?;
        if self.marks.is_empty() && clear.is_none() {
            return Ok(());
        }
        // New letters have to be there before somebody reads them.
        cmd.after();
        let (marks, clips, stops) = (cmd.give(&self.marks)?, cmd.give(&self.clips)?, cmd.give(&self.stops)?);
        let size = [out.width() as f32, out.height() as f32];
        let light = blending == Blending::Light;
        let draw = |drawing: &mut heaven_gpu::Drawing| {
            for run in &self.runs {
                let shader = run.pass.map_or(&self.write, |it| &self.passes[it.0 as usize].1);
                let push = Push { marks, clips, stops, data: run.data, pictures: run.pictures, size, light: light.into(), first: run.first };
                drawing.with(&shader[blending as usize], &push).vertices(6, run.count, 0);
            }
        };
        if light && out.kind.format != LIGHT {
            cmd.draw_light(Target { image: out, clear }, draw);
        } else {
            cmd.draw(out.width(), out.height(), &[Target { image: out, clear }], None, draw);
        }
        cmd.after();
        Ok(())
    }

    /// First the eyes, under all words.
    pub fn look(&mut self, cmd: &mut Cmd, out: &Image, eyes: Eyes) -> Result<()> {
        // From here on the lids are outside of the picture.
        if eyes.lids > 0.95 && eyes.smear <= 0.0 {
            return Ok(());
        }
        if self.under.as_ref().is_none_or(|it| it.kind.size != out.kind.size) {
            self.under = Some(cmd.image("before the eyelids", ImageKind::work(out.kind.format, out.width(), out.height()))?);
        }
        let under = self.under.as_ref().context("just made")?;
        #[repr(C)]
        #[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
        struct Push {
            from: u32,
            to: u32,
            size: [f32; 2],
            lids: f32,
            smear: f32,
            copy: u32,
        }
        for (from, to, copy) in [(out, under, 1), (under, out, 0)] {
            let push =
                Push { from: from.sampled, to: to.storage[0], size: [out.width() as f32, out.height() as f32], lids: eyes.lids, smear: eyes.smear, copy };
            cmd.pixels(&self.look, &push, out.width(), out.height());
            cmd.after();
        }
        Ok(())
    }

    fn strokes(&mut self, cmd: &mut Cmd, strokes: &[Stroke], stand: Stand) -> Result<()> {
        strokes.iter().try_for_each(|it| self.stroke(cmd, it, stand))
    }

    fn mark(&self, stand: Stand, rect: Rect, kind: Kind, ink: Ink, about: [f32; 4]) -> Mark {
        Mark {
            low: rect.low,
            high: rect.high,
            from: Vec2::ZERO,
            to: Vec2::ZERO,
            ink,
            about,
            turn: stand.turn.matrix2.to_cols_array(),
            step: stand.turn.translation,
            kind: kind as u32,
            picture: 0,
            clip: stand.clip,
            first: 0,
            count: 0,
            mix: 0,
            wide: 0.0,
            angle: 0.0,
            share: stand.share,
            spare: 0,
            border: [0.0; 4],
        }
    }

    /// Drawn with the marks before it, unless those need another shader.
    fn put(&mut self, mark: Mark) {
        let first = self.marks.len() as u32;
        self.marks.push(mark);
        match self.runs.last_mut().filter(|it| it.pass.is_none()) {
            Some(run) => run.count += 1,
            None => self.runs.push(Run { pass: None, first, count: 1, data: 0, pictures: [0; 4] }),
        }
    }

    fn stroke(&mut self, cmd: &mut Cmd, stroke: &Stroke, stand: Stand) -> Result<()> {
        let mark = match stroke {
            Stroke::Text { text, hand, em, at, apart, shadow, ink } => {
                // These have always begun on a whole pixel.
                let at = at.round();
                return self.text(cmd, text, (*hand).into(), *em, at, *apart, *shadow, *ink, stand);
            }
            Stroke::Write { text, font, em, at, apart, ink } => return self.text(cmd, text, *font, *em, *at, *apart, false, *ink, stand),
            Stroke::Plain { rect, ink } => self.mark(stand, *rect, Kind::Plain, *ink, [0.0; 4]),
            Stroke::Shade { rect, soft, ink } => self.mark(stand, *rect, Kind::Shade, *ink, [*soft, 0.0, 0.0, 0.0]),
            Stroke::Fade { rect, shares, ink } => self.mark(stand, *rect, Kind::Fade, *ink, *shares),
            Stroke::Photo { rect, photo, much } => {
                if self.photo.as_ref().is_none_or(|it| !Arc::ptr_eq(&it.0, photo)) {
                    let kind = ImageKind::texture(vk::Format::R8G8B8A8_UNORM, photo.size[0], photo.size[1], 1);
                    let image = cmd.image("photo", kind)?;
                    cmd.load_part(&photo.pixels, &image, [0, 0], photo.size)?;
                    self.photo = Some((photo.clone(), image));
                }
                let picture = self.photo.as_ref().map_or(0, |it| it.1.sampled);
                Mark { picture, ..self.mark(stand, *rect, Kind::Photo, [1.0, 1.0, 1.0, *much], [0.0; 4]) }
            }
            Stroke::Sign { rect, sign, ink } => self.mark(stand, *rect, Kind::Sign, *ink, [*sign as u32 as f32, 0.0, 0.0, 0.0]),
            Stroke::Coffin { rect, part, ink } => {
                let room = (ROOM * rect.size().y).ceil();
                let (kind, empty) = match part {
                    Part::Edge => (Kind::Edge, -1.0),
                    Part::Shadow => (Kind::Shadow, -1.0),
                    Part::Body(full) => (Kind::Body, if *full < 1.0 { 1.0 - full } else { -1.0 }),
                };
                self.mark(stand, rect.grow(Vec2::splat(room)), kind, *ink, [room, empty, 0.0, 0.0])
            }
            Stroke::Card { rect, radii, fill, border } => {
                if rect.size().min_element() <= 0.0 {
                    return Ok(());
                }
                let mut mark = self.card(stand, *rect, *radii, fill)?;
                if let Some(border) = border.filter(|it| it.wide > 0.0) {
                    mark.wide = border.wide;
                    mark.border = border.ink;
                } else if mark.ink[3] <= 0.0 {
                    return Ok(());
                }
                mark
            }
            Stroke::Own { rect, pass, data, images } => {
                if rect.size().min_element() <= 0.0 {
                    return Ok(());
                }
                ensure!((pass.0 as usize) < self.passes.len(), "a pass that is not there");
                // Never pass an invalid descriptor to a shader expecting a supplied picture.
                if images.iter().flatten().any(|id| !self.images.contains_key(id)) {
                    return Ok(());
                }
                let run = Run {
                    pass: Some(*pass),
                    first: self.marks.len() as u32,
                    count: 1,
                    data: cmd.give(data)?,
                    pictures: images.map(|it| it.and_then(|id| self.images.get(&id)).map_or(NONE, |it| it.sampled)),
                };
                ensure!(!run.pictures.contains(&stand.target), "a canvas cannot sample itself");
                self.runs.push(run);
                let mark = self.mark(stand, *rect, Kind::Own, [1.0; 4], [0.0; 4]);
                self.marks.push(mark);
                return Ok(());
            }
            Stroke::Group { place, strokes } => {
                let turn = stand.turn * place.turn;
                // Nothing is left of what is as flat as paper from the side, and nothing turns back from there.
                if turn.matrix2.determinant().abs() < 1e-9 || place.share <= 0.0 {
                    return Ok(());
                }
                let mut inner = Stand { turn, share: stand.share * place.share, ..stand };
                if let Some(clip) = place.clip {
                    if clip.rect.size().min_element() <= 0.0 {
                        return Ok(());
                    }
                    let back = turn.inverse();
                    inner.clip = self.clips.len() as u32;
                    self.clips.push(ClipRow {
                        low: clip.rect.low,
                        high: clip.rect.high,
                        radii: clip.radii,
                        back: back.matrix2.to_cols_array(),
                        off: back.translation,
                        outer: stand.clip,
                        spare: 0,
                    });
                }
                return self.strokes(cmd, strokes, inner);
            }
        };
        self.put(mark);
        Ok(())
    }

    fn card(&mut self, stand: Stand, rect: Rect, radii: [f32; 4], fill: &Fill) -> Result<Mark> {
        let clear = || self.mark(stand, rect, Kind::Card, [0.0; 4], radii);
        let mark = match fill {
            Fill::Ink(ink) => self.mark(stand, rect, Kind::Card, *ink, radii),
            Fill::Gradient(it) if it.stops.is_empty() => clear(),
            Fill::Gradient(it) => {
                let first = self.stops.len() as u32;
                self.stops.extend(it.stops.iter().map(|(at, ink)| Stop { ink: *ink, at: *at, spare: [0.0; 3] }));
                let mark = self.mark(stand, rect, Kind::Gradient, [1.0; 4], radii);
                Mark { first, count: it.stops.len() as u32, mix: it.mix as u32, angle: it.angle, ..mark }
            }
            Fill::Image { image, part, ink } => {
                // One that was taken away shows nothing.
                let Some(picture) = self.images.get(image).filter(|it| it.kind.format == LIGHT).map(|it| it.sampled) else { return Ok(clear()) };
                ensure!(picture != stand.target, "a canvas cannot sample itself");
                Mark { picture, from: part.low, to: part.high, ..self.mark(stand, rect, Kind::Image, *ink, radii) }
            }
        };
        Ok(mark)
    }

    #[allow(clippy::too_many_arguments)]
    fn text(&mut self, cmd: &mut Cmd, text: &str, font: FontId, em: f32, at: Vec2, apart: f32, shadow: bool, ink: Ink, stand: Stand) -> Result<()> {
        // Rasterize the same glyph phase throughout a translation. Switching phase at integer
        // origins makes every letter jump between a filtered outline and a new rasterization.
        let still = stand.turn.matrix2.abs_diff_eq(Mat2::IDENTITY, 1e-5);
        let seen = stand.turn.matrix2.determinant().abs().sqrt();
        let made = if still || (seen - 1.0).abs() < 1e-3 { em } else { 2f32.powf(((em * seen).log2() * 4.0).ceil() / 4.0) };
        if !(made > 0.0 && made.is_finite()) {
            return Ok(());
        }
        let small = em / made;
        let row = self.fonts.shape(text, font);
        let mut letters = Vec::with_capacity(row.letters.len());
        for (index, glyph) in row.letters.iter().enumerate() {
            let mut pen = (glyph.at + vec2(apart * index as f32, 0.0)) * em;
            let mut quarter = 0;
            if still {
                let quarters = (pen.x * 4.0).round() as i32;
                (pen, quarter) = (vec2(quarters.div_euclid(4) as f32, pen.y.round()), quarters.rem_euclid(4) as u8);
            }
            let kept = self.letter(cmd, Letter { font: glyph.font, id: glyph.id, em: (made * 64.0).round() as u32, quarter })?;
            if kept.size != Vec2::ZERO {
                let page = &self.pages[kept.page].image;
                let (low, side) = (at + pen + kept.off * small, vec2(page.width() as f32, page.height() as f32));
                letters.push(Mark {
                    from: kept.at / side,
                    to: (kept.at + kept.size) / side,
                    picture: page.sampled,
                    ..self.mark(stand, Rect::new(low, low + kept.size * small), Kind::Letter, ink, [0.0; 4])
                });
            }
        }
        for (reach, deep) in RINGS.into_iter().filter(|_| shadow) {
            for turn in 0..COPIES {
                let (sin, cos) = (std::f32::consts::TAU * (turn as f32 + 0.5) / COPIES as f32).sin_cos();
                let off = vec2(cos, sin + 0.25) * (reach * em).max(1.0);
                let ink = [DARK[0], DARK[1], DARK[2], deep * ink[3]];
                letters.iter().for_each(|it| self.put(Mark { low: it.low + off, high: it.high + off, ink, ..*it }));
            }
        }
        letters.into_iter().for_each(|it| self.put(it));
        Ok(())
    }

    fn letter(&mut self, cmd: &mut Cmd, letter: Letter) -> Result<Kept> {
        if let Some(kept) = self.kept.get(&letter) {
            self.pages[kept.page].last = self.turn;
            return Ok(*kept);
        }
        let font = font(self.fonts.bytes(letter.font)).context("a font")?;
        let mut scaler = self.scale.builder(font).size(letter.em as f32 / 64.0).build();
        let image =
            Render::new(&[Source::Outline]).format(Format::Alpha).offset(Vector::new(f32::from(letter.quarter) / 4.0, 0.0)).render(&mut scaler, letter.id);
        let mut kept = Kept::default();
        if let Some(image) = image.filter(|it| it.placement.width > 0 && it.placement.height > 0) {
            let size = [image.placement.width + 2 * AROUND, image.placement.height + 2 * AROUND];
            let mut texels = vec![0u8; (size[0] * size[1]) as usize];
            for (from, to) in image.data.chunks_exact(image.placement.width as usize).zip(texels.chunks_exact_mut(size[0] as usize).skip(AROUND as usize)) {
                to[AROUND as usize..][..from.len()].copy_from_slice(from);
            }
            let (page, at) = self.room(cmd, size)?;
            cmd.load_part(&texels, &self.pages[page].image, at, size)?;
            let around = AROUND as f32;
            kept = Kept {
                page,
                at: vec2(at[0] as f32, at[1] as f32),
                size: vec2(size[0] as f32, size[1] as f32),
                off: vec2(image.placement.left as f32 - around, -image.placement.top as f32 - around),
            };
        }
        // Empty outlines (including spaces) have no page to evict them from.
        if kept.size != Vec2::ZERO {
            self.kept.insert(letter, kept);
        }
        Ok(kept)
    }

    /// A free place for a letter, and in which picture.
    fn room(&mut self, cmd: &mut Cmd, size: [u32; 2]) -> Result<(usize, [u32; 2])> {
        let turn = self.turn;
        for (index, page) in self.pages.iter_mut().enumerate().rev() {
            if let Some(at) = page.room(size) {
                page.last = turn;
                return Ok((index, at));
            }
        }
        let side = size.map(|it| it.max(SIDE));
        // Nothing of what is being written points into a picture that was last read before. The card reads the old letters before it
        // gets the new ones, because everything that is drawn waits for what came before.
        let old = (0..self.pages.len()).filter(|it| self.pages[*it].last < turn).min_by_key(|it| self.pages[*it].last);
        let index = match old.filter(|_| self.pages.len() >= PAGES) {
            Some(index) => {
                self.kept.retain(|_, it| it.page != index);
                index
            }
            None => self.pages.len(),
        };
        if self.pages.get(index).is_none_or(|it| it.image.width() < side[0] || it.image.height() < side[1]) {
            let kind = ImageKind::texture(vk::Format::R8_UNORM, side[0], side[1], 1);
            let page = Page { image: cmd.image("letters", kind)?, pen: [0, 0], high: 0, last: turn };
            if index < self.pages.len() { self.pages[index] = page } else { self.pages.push(page) }
        }
        let page = &mut self.pages[index];
        (page.pen, page.high, page.last) = ([0, 0], 0, turn);
        Ok((index, page.room(size).context("a letter that fits nowhere")?))
    }
}
