//! Plain 2D overlay data and CPU font shaping, independent of the GPU renderer.

use std::{
    collections::HashMap,
    path::Path,
    sync::{Arc, OnceLock},
};

use anyhow::{Context, Result, ensure};
use glam::{Affine2, Mat2, Vec2, vec2};
use swash::{
    FontRef,
    scale::{Render, ScaleContext, Source},
    shape::ShapeContext,
    zeno::{Format, Vector},
};

/// Two font roles: `Reading` for body text and captions, `Black` for display titles or emphasis.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Hand {
    Reading,
    Black,
}

/// One font of a [`Fonts`]. The two hands are the first two, and [`Fonts::add`] gives the others.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FontId(pub u32);

impl From<Hand> for FontId {
    fn from(hand: Hand) -> Self {
        Self(hand as u32)
    }
}

/// A picture on the card that strokes can show. The renderer gives these out and never uses one twice.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ImageId(pub u32);

/// A fragment shader of the consumer that fills one rectangle.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PassId(pub u32);

/// Red, green and blue as the screen shows them, and how much of it. All from 0 to 1.
pub type Ink = [f32; 4];

/// The dark behind all words.
pub const DARK: [f32; 3] = [11.0 / 255.0, 6.0 / 255.0, 13.0 / 255.0];

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect {
    pub low: Vec2,
    pub high: Vec2,
}

impl Rect {
    pub fn new(low: Vec2, high: Vec2) -> Self {
        Self { low, high }
    }

    pub fn size(&self) -> Vec2 {
        self.high - self.low
    }

    pub fn middle(&self) -> Vec2 {
        (self.low + self.high) / 2.0
    }

    pub fn grow(&self, by: Vec2) -> Self {
        Self { low: self.low - by, high: self.high + by }
    }

    /// Where both are. Empty when they do not touch.
    pub fn within(&self, other: &Self) -> Self {
        let low = self.low.max(other.low);
        Self { low, high: self.high.min(other.high).max(low) }
    }

    pub fn holds(&self, at: Vec2) -> bool {
        at.cmpge(self.low).all() && at.cmplt(self.high).all()
    }
}

/// Everything is in pixels from the left and the top.
#[derive(Clone, Debug, PartialEq)]
pub enum Stroke {
    /// `at` lies on the line the letters stand on, and `em` is their size. `apart` is extra room between them, in ems.
    Text {
        text: String,
        hand: Hand,
        em: f32,
        at: Vec2,
        apart: f32,
        shadow: bool,
        ink: Ink,
    },
    Plain {
        rect: Rect,
        ink: Ink,
    },
    /// Dark that fades out before the edge, over so many pixels.
    Shade {
        rect: Rect,
        soft: f32,
        ink: Ink,
    },
    /// From left to right through four shares of the ink.
    Fade {
        rect: Rect,
        shares: [f32; 4],
        ink: Ink,
    },
    Coffin {
        rect: Rect,
        part: Part,
        ink: Ink,
    },
    /// A picture out of a file, as wide and as high as the box.
    Photo {
        rect: Rect,
        photo: Arc<Photo>,
        much: f32,
    },
    /// What stands on a button of a PlayStation, because our fonts do not have it.
    Sign {
        rect: Rect,
        sign: Sign,
        ink: Ink,
    },
    /// Letters of any font. The baseline origin `at` can move by fractions of a pixel.
    Write {
        text: String,
        font: FontId,
        em: f32,
        at: Vec2,
        apart: f32,
        ink: Ink,
    },
    /// A rectangle with round corners. `radii` go around from the upper left one, clockwise. The border lies inside `rect`, over the fill.
    Card {
        rect: Rect,
        radii: [f32; 4],
        fill: Fill,
        border: Option<Border>,
    },
    /// What a shader of the consumer makes of it. `data` is what that shader reads, byte for byte.
    Own {
        rect: Rect,
        pass: PassId,
        data: Arc<[u8]>,
        images: [Option<ImageId>; 4],
    },
    /// All of these together moved, turned, faded or cut off. A group can stand in a group.
    Group {
        place: Place,
        strokes: Vec<Stroke>,
    },
}

impl Stroke {
    /// A straight line of this width, with flat ends.
    pub fn line(from: Vec2, to: Vec2, wide: f32, ink: Ink) -> Self {
        let along = to - from;
        let rect = Rect::new(vec2(0.0, -wide / 2.0), vec2(along.length(), wide / 2.0));
        let place = Place { turn: Affine2::from_angle_translation(along.to_angle(), from), ..Place::default() };
        Self::Group { place, strokes: vec![Self::Card { rect, radii: [0.0; 4], fill: Fill::Ink(ink), border: None }] }
    }
}

/// Where a group stands, and how much of it is seen.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    /// From the pixels of what is inside to those outside.
    pub turn: Affine2,
    /// Multiplies the share of each stroke by itself, so what lies under another one shines through it.
    pub share: f32,
    /// In the pixels of what is inside, so it turns along.
    pub clip: Option<Clip>,
}

impl Default for Place {
    fn default() -> Self {
        Self { turn: Affine2::IDENTITY, share: 1.0, clip: None }
    }
}

impl Place {
    pub fn moved(by: Vec2) -> Self {
        Self { turn: Affine2::from_translation(by), ..Self::default() }
    }

    /// Larger or smaller and turned around a point. The angle is in radians, clockwise on the screen.
    pub fn turned(around: Vec2, angle: f32, scale: Vec2) -> Self {
        let matrix2 = Mat2::from_scale_angle(scale, angle);
        Self { turn: Affine2::from_mat2_translation(matrix2, around - matrix2 * around), ..Self::default() }
    }

    pub fn faded(share: f32) -> Self {
        Self { share, ..Self::default() }
    }

    pub fn clipped(rect: Rect) -> Self {
        Self { clip: Some(Clip { rect, radii: [0.0; 4] }), ..Self::default() }
    }
}

/// Nothing is seen outside of this rectangle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Clip {
    pub rect: Rect,
    pub radii: [f32; 4],
}

#[derive(Clone, Debug, PartialEq)]
pub enum Fill {
    Ink(Ink),
    Gradient(Gradient),
    /// `part` is the piece of the picture to show, from 0 to 1. `ink` multiplies it.
    Image {
        image: ImageId,
        part: Rect,
        ink: Ink,
    },
}

impl Fill {
    /// All of a picture, as it is.
    pub fn image(image: ImageId) -> Self {
        Self::Image { image, part: Rect::new(Vec2::ZERO, Vec2::ONE), ink: [1.0; 4] }
    }
}

/// Along a line through the middle, long enough for the corners to have the outer inks, as in CSS.
#[derive(Clone, Debug, PartialEq)]
pub struct Gradient {
    /// Radians clockwise from up. A quarter turn goes from left to right.
    pub angle: f32,
    /// Where each ink stands, from 0 to 1 and in that order.
    pub stops: Vec<(f32, Ink)>,
    pub mix: Mix,
}

/// In which numbers two inks are mixed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Mix {
    /// As the screen shows them.
    #[default]
    Screen,
    /// As light.
    Light,
    /// As eyes see them.
    Oklab,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Border {
    pub wide: f32,
    pub ink: Ink,
}

/// How strokes lie over each other and over the picture.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Blending {
    /// In the numbers of the screen.
    #[default]
    Screen,
    /// As light, as most game engines and compositors do it.
    Light,
}

/// Strokes for a picture of their own, with nothing behind them. They always blend as light.
#[derive(Clone, Debug, PartialEq)]
pub struct Canvas {
    pub image: ImageId,
    pub strokes: Vec<Stroke>,
}

/// A picture with all of its smaller versions, ready for the card. Making one takes a while for a large photo and needs no card, so
/// that can happen on any thread.
#[derive(Clone, PartialEq, Eq)]
pub struct Picture {
    size: [u32; 2],
    /// From large to small. Red, green, blue and alpha, with the colour already multiplied by the alpha as light, in the numbers of
    /// the screen.
    mips: Vec<Vec<u8>>,
}

impl std::fmt::Debug for Picture {
    fn fmt(&self, out: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(out, "a picture of {} x {}", self.size[0], self.size[1])
    }
}

impl Picture {
    pub fn size(&self) -> [u32; 2] {
        self.size
    }

    /// Premultiplied RGBA in sRGB, largest level first.
    pub fn mips(&self) -> &[Vec<u8>] {
        &self.mips
    }

    /// From rows of red, green, blue and alpha from the top, where the colour is not multiplied yet, as in a PNG.
    pub fn new(size: [u32; 2], pixels: &[u8]) -> Result<Self> {
        let [wide, high] = size.map(|it| it as usize);
        ensure!(
            wide > 0 && high > 0 && wide.checked_mul(high).and_then(|it| it.checked_mul(4)) == Some(pixels.len()),
            "{} bytes are no picture of {wide} x {high}",
            pixels.len()
        );
        let mut light: Vec<[f32; 4]> = pixels
            .chunks_exact(4)
            .map(|it| {
                let share = f32::from(it[3]) / 255.0;
                [to_light(it[0]) * share, to_light(it[1]) * share, to_light(it[2]) * share, share]
            })
            .collect();
        let pack = |light: &[[f32; 4]]| -> Vec<u8> {
            light.iter().flat_map(|it| [to_screen(it[0]), to_screen(it[1]), to_screen(it[2]), (it[3] * 255.0).round() as u8]).collect()
        };
        let mut mips = vec![pack(&light)];
        let (mut w, mut h) = (wide, high);
        while w.max(h) > 1 {
            let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
            let mut next = Vec::with_capacity(nw * nh);
            for y in 0..nh {
                for x in 0..nw {
                    // Weight partial texels by area. For instance, the middle column of a 5-wide source
                    // contributes half to each output column, and the other four contribute once.
                    let mut sum = [0.0; 4];
                    for j in y * h / nh..((y + 1) * h).div_ceil(nh) {
                        let dy = ((j + 1) * nh).min((y + 1) * h) - (j * nh).max(y * h);
                        for i in x * w / nw..((x + 1) * w).div_ceil(nw) {
                            let dx = ((i + 1) * nw).min((x + 1) * w) - (i * nw).max(x * w);
                            let share = (dx * dy) as f32 / (w * h) as f32;
                            (0..4).for_each(|part| sum[part] += light[j * w + i][part] * share);
                        }
                    }
                    next.push(sum);
                }
            }
            (light, w, h) = (next, nw, nh);
            mips.push(pack(&light));
        }
        Ok(Self { size, mips })
    }
}

/// From a number of the screen to light, both from 0 to 1.
fn light_of(screen: f32) -> f32 {
    if screen <= 0.04045 { screen / 12.92 } else { ((screen + 0.055) / 1.055).powf(2.4) }
}

fn to_light(byte: u8) -> f32 {
    static TABLE: OnceLock<[f32; 256]> = OnceLock::new();
    TABLE.get_or_init(|| std::array::from_fn(|it| light_of(it as f32 / 255.0)))[byte as usize]
}

fn to_screen(light: f32) -> u8 {
    static TABLE: OnceLock<Vec<u8>> = OnceLock::new();
    let table = TABLE.get_or_init(|| {
        let screen = |it: f32| if it <= 0.0031308 { it * 12.92 } else { 1.055 * it.powf(1.0 / 2.4) - 0.055 };
        (0..=u16::MAX).map(|it| (screen(f32::from(it) / 65535.0) * 255.0).round() as u8).collect()
    });
    table[(light.clamp(0.0, 1.0) * 65535.0).round() as usize]
}

/// Rows of red, green, blue and alpha, from the top.
#[derive(PartialEq, Eq)]
pub struct Photo {
    pub size: [u32; 2],
    pub pixels: Vec<u8>,
}

impl std::fmt::Debug for Photo {
    fn fmt(&self, out: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(out, "a photo of {} x {}", self.size[0], self.size[1])
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Sign {
    Cross,
    Circle,
    Square,
    Triangle,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Part {
    Edge,
    /// Filled from the foot up, to this share of its height.
    Body(f32),
    /// The soft dark around it.
    Shadow,
}

/// The eyes of the one we look through.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Eyes {
    /// 1 is open and 0 is closed.
    pub lids: f32,
    /// How much lies on them, from 0 to 1.
    pub smear: f32,
}

impl Default for Eyes {
    fn default() -> Self {
        Self { lids: 1.0, smear: 0.0 }
    }
}

/// Which letters stand on a line, where each begins, and how wide it is. All for an em of one pixel, because these fonts
/// scale evenly.
pub struct Row<T = (u16, Vec2)> {
    pub letters: Vec<T>,
    pub wide: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Glyph {
    /// Another one than was asked for when that does not have this letter.
    pub font: FontId,
    pub id: u16,
    pub at: Vec2,
}

/// How much room a line of words takes, in pixels.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Line {
    pub wide: f32,
    /// Above and below the line the letters stand on, both positive.
    pub ascent: f32,
    pub descent: f32,
    /// What the font wants between two lines.
    pub leading: f32,
}

impl Line {
    /// From one line to the next.
    pub fn high(&self) -> f32 {
        self.ascent + self.descent + self.leading
    }
}

#[derive(Clone)]
struct Face {
    bytes: Arc<[u8]>,
    /// Extra room behind every letter, in ems.
    air: f32,
}

/// The fonts, and how wide words are in them. A copy shares the files, so that whoever lays out words can have one of their own.
pub struct Fonts {
    faces: Vec<Face>,
    fallback: Option<FontId>,
    shapes: ShapeContext,
    rows: HashMap<(FontId, String), Arc<Row<Glyph>>>,
}

impl Clone for Fonts {
    fn clone(&self) -> Self {
        Self::of(self.faces.clone(), self.fallback)
    }
}

/// The air of the two hands. Matches Unreal's whole-pixel glyph advance rounding on average. Fonts that are added have none.
const AIR: f32 = 0.0098;

/// Lines to remember before all are thrown away. A scene has a few hundred.
const ROWS: usize = 4096;

impl Fonts {
    fn of(faces: Vec<Face>, fallback: Option<FontId>) -> Self {
        Self { faces, fallback, shapes: ShapeContext::new(), rows: HashMap::new() }
    }

    fn pair(reading: Vec<u8>, display: Vec<u8>) -> Self {
        Self::of([reading, display].map(|bytes| Face { bytes: bytes.into(), air: AIR }).into(), None)
    }

    /// Without any letters in the two hands, for scenes without words or with only [`Fonts::add`].
    pub fn empty() -> Self {
        Self::pair(Vec::new(), Vec::new())
    }

    /// Build a font pair from in-memory TrueType/OpenType bytes.
    pub fn from_bytes(reading: Vec<u8>, display: Vec<u8>) -> Result<Self> {
        font(&reading).context("reading font bytes are not a valid font")?;
        font(&display).context("display font bytes are not a valid font")?;
        Ok(Self::pair(reading, display))
    }

    /// Open a font pair from explicit file paths (tracked via [`crate::trail`]).
    pub fn open_pair(reading: &Path, display: &Path) -> Result<Self> {
        let read = |path: &Path| -> Result<Vec<u8>> {
            let bytes = crate::trail::read(path).with_context(|| format!("reading font {}", path.display()))?;
            font(&bytes).with_context(|| format!("{} is not a valid font", path.display()))?;
            Ok(bytes)
        };
        Ok(Self::pair(read(reading)?, read(display)?))
    }

    /// Open named reading and display font files inside `folder`.
    pub fn open_in(folder: &Path, reading: &str, display: &str) -> Result<Self> {
        Self::open_pair(&folder.join(reading), &folder.join(display))
    }

    /// One more font, at any time. Its letters stand exactly as far apart as the font says.
    pub fn add(&mut self, bytes: impl Into<Arc<[u8]>>) -> Result<FontId> {
        let bytes = bytes.into();
        font(&bytes).context("these bytes are not a valid font")?;
        self.faces.push(Face { bytes, air: 0.0 });
        Ok(FontId(self.faces.len() as u32 - 1))
    }

    /// Where letters come from that a font does not have.
    pub fn fall_back(&mut self, font: Option<FontId>) {
        self.fallback = font.filter(|id| !self.bytes(*id).is_empty());
        self.rows.clear();
    }

    /// Whether this one began as a copy of the other, so that each number still means the same font.
    pub fn follows(&self, other: &Self) -> bool {
        self.faces.len() >= other.faces.len() && self.faces.iter().zip(&other.faces).all(|(one, two)| Arc::ptr_eq(&one.bytes, &two.bytes))
    }

    /// Nothing for a font that is not there.
    pub fn bytes(&self, font: impl Into<FontId>) -> &[u8] {
        self.faces.get(font.into().0 as usize).map_or(&[], |it| &it.bytes)
    }

    /// The original single-font layout. Use [`Fonts::shape`] to see which face supplied a fallback glyph.
    pub fn row(&mut self, text: &str, hand: Hand) -> Arc<Row> {
        let row = self.shape(text, hand);
        Arc::new(Row { letters: row.letters.iter().map(|glyph| (glyph.id, glyph.at)).collect(), wide: row.wide })
    }

    /// Positioned glyphs in ems, including the face used for each one.
    pub fn shape(&mut self, text: &str, font: impl Into<FontId>) -> Arc<Row<Glyph>> {
        let font = font.into();
        if self.bytes(font).is_empty() {
            return Arc::new(Row { letters: Vec::new(), wide: 0.0 });
        }
        let key = (font, text.to_owned());
        if let Some(row) = self.rows.get(&key) {
            return row.clone();
        }
        let mut row = Row { letters: Vec::new(), wide: 0.0 };
        self.append(text, key.0, self.fallback.filter(|it| *it != key.0), &mut row);
        if self.rows.len() >= ROWS {
            self.rows.clear();
        }
        let row = Arc::new(row);
        self.rows.insert(key, row.clone());
        row
    }

    fn append(&mut self, text: &str, id: FontId, fallback: Option<FontId>, row: &mut Row<Glyph>) {
        let Some(Face { bytes, air }) = self.faces.get(id.0 as usize).cloned() else { return };
        let Some(font) = font(&bytes) else { return };
        // The kerning of the font comes along by itself.
        let mut shaper = self.shapes.builder(font).size(1.0).build();
        shaper.add_str(text);
        // Pieces of the text in a row that this font has, or does not have.
        let mut pieces: Vec<(bool, std::ops::Range<usize>, Vec<(u16, Vec2, f32)>)> = Vec::new();
        shaper.shape_with(|cluster| {
            let missing = fallback.is_some() && cluster.glyphs.iter().any(|it| it.id == 0);
            let range = cluster.source.to_range();
            if pieces.last().is_none_or(|it| it.0 != missing) {
                pieces.push((missing, range.clone(), Vec::new()));
            }
            if let Some(piece) = pieces.last_mut() {
                piece.1 = piece.1.start.min(range.start)..piece.1.end.max(range.end);
                piece.2.extend(cluster.glyphs.iter().map(|it| (it.id, vec2(it.x, -it.y), it.advance)));
            }
        });
        for (missing, range, glyphs) in pieces {
            if let Some(other) = fallback.filter(|_| missing)
                && let Some(text) = text.get(range)
            {
                self.append(text, other, None, row);
                continue;
            }
            for (glyph, off, advance) in glyphs {
                row.letters.push(Glyph { font: id, id: glyph, at: vec2(row.wide, 0.0) + off });
                row.wide += advance + air;
            }
        }
    }

    /// In pixels, for letters of this size.
    pub fn wide(&mut self, text: &str, font: impl Into<FontId>, em: f32) -> f32 {
        self.shape(text, font).wide * em
    }

    /// All that a layout has to know about words of this size, with `apart` ems of extra room between the letters.
    pub fn line(&mut self, text: &str, font: impl Into<FontId>, em: f32, apart: f32) -> Line {
        let id = font.into();
        let row = self.shape(text, id);
        let wide = (row.wide + apart * row.letters.len().saturating_sub(1) as f32) * em;
        let leading = self::font(self.bytes(id)).map_or(0.0, |it| it.metrics(&[]).scale(1.0).leading);
        let (ascent, descent) = self.reach(id);
        Line { wide, ascent: ascent * em, descent: descent * em, leading: leading * em }
    }

    /// Rasterize text into a caller-supplied pixel callback, for painting onto
    /// textures or in-world displays. Coordinates are integer pixels relative
    /// to the baseline and coverage is in `0.0..=1.0`.
    pub fn paint(&mut self, text: &str, font: impl Into<FontId>, em: f32, mut pixel: impl FnMut(i32, i32, f32)) {
        let row = self.shape(text, font);
        let mut scale = ScaleContext::new();
        for glyph in &row.letters {
            let Some(font) = self::font(self.bytes(glyph.font)) else { continue };
            let mut scaler = scale.builder(font).size(em).build();
            let at = glyph.at * em;
            let render = Render::new(&[Source::Outline]).format(Format::Alpha).offset(Vector::new(at.x - at.x.floor(), 0.0)).render(&mut scaler, glyph.id);
            if let Some(image) = render {
                let w = image.placement.width as usize;
                for (i, &v) in image.data.iter().enumerate() {
                    let x = at.x.floor() as i32 + image.placement.left + (i % w) as i32;
                    let y = at.y.round() as i32 - image.placement.top + (i / w) as i32;
                    pixel(x, y, f32::from(v) / 255.0);
                }
            }
        }
    }

    /// How far the font reaches above and below the line the letters stand on, for letters of one pixel.
    pub fn reach(&self, font: impl Into<FontId>) -> (f32, f32) {
        self::font(self.bytes(font)).map_or((1.0, 0.0), |font| {
            let about = font.metrics(&[]).scale(1.0);
            (about.ascent, about.descent)
        })
    }
}

fn font(bytes: &[u8]) -> Option<FontRef<'_>> {
    FontRef::from_index(bytes, 0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_fonts_measure_zero_and_invalid_bytes_are_refused() {
        let mut fonts = Fonts::empty();
        assert_eq!(fonts.wide("hello", Hand::Reading, 16.0), 0.0);
        assert_eq!(fonts.reach(Hand::Black), (1.0, 0.0));
        assert!(Fonts::from_bytes(b"not a font".to_vec(), b"also bad".to_vec()).is_err());
        assert!(fonts.add(b"not a font".to_vec()).is_err());
        assert_eq!(fonts.line("hello", FontId(9), 16.0, 0.0).wide, 0.0, "a font that is not there");
    }

    #[test]
    fn smaller_pictures_keep_the_light_and_no_colour_of_what_is_clear() {
        // White next to black is half of the light, and that is 188 on a screen.
        let picture = Picture::new([2, 1], &[255, 255, 255, 255, 0, 0, 0, 255]).unwrap();
        assert_eq!(picture.mips, [vec![255, 255, 255, 255, 0, 0, 0, 255], vec![188, 188, 188, 255]]);
        // The red of a clear pixel does not leak into the green one beside it.
        let picture = Picture::new([2, 1], &[255, 0, 0, 0, 0, 255, 0, 255]).unwrap();
        assert_eq!(picture.mips[1], [0, 188, 0, 128]);
        assert_eq!(Picture::new([5, 3], &[200; 60]).unwrap().mips.iter().map(Vec::len).collect::<Vec<_>>(), [60, 8, 4]);
        assert!(Picture::new([2, 2], &[0; 4]).is_err());
        let mut stripe = [0; 20];
        stripe[8..12].fill(255);
        assert_eq!(Picture::new([5, 1], &stripe).unwrap().mips[2], [124, 124, 124, 51]);
    }

    /// Two small pieces of one family. The bold one has letters that the other does not have.
    fn family() -> (Fonts, FontId, FontId) {
        let mut fonts = Fonts::empty();
        let book = fonts.add(include_bytes!("../tests/fixtures/book.ttf").to_vec()).unwrap();
        let bold = fonts.add(include_bytes!("../tests/fixtures/bold.ttf").to_vec()).unwrap();
        (fonts, book, bold)
    }

    #[test]
    fn added_fonts_measure_what_the_font_says() {
        let (mut fonts, book, bold) = family();
        assert_eq!((book, bold), (FontId(2), FontId(3)));
        // 1303 and 1425 of 2048 units, as the files have it.
        let digit = [fonts.wide("0", book, 2048.0), fonts.wide("0", bold, 2048.0)];
        assert!((digit[0] - 1303.0).abs() < 0.01 && (digit[1] - 1425.0).abs() < 0.01, "{digit:?}");
        let line = fonts.line("000", book, 100.0, 0.1);
        assert!((line.wide - 3.0 * 130300.0 / 2048.0 - 20.0).abs() < 0.01, "{line:?}");
        assert!((line.high() - 116.4).abs() < 0.1 && line.ascent > 3.0 * line.descent, "{line:?}");
        // The hands keep their air.
        let bytes = fonts.bytes(book).to_vec();
        let mut hands = Fonts::from_bytes(bytes.clone(), bytes).unwrap();
        let row: Arc<Row> = hands.row("0", Hand::Black);
        let &(id, at) = &row.letters[0];
        assert_ne!(id, 0);
        assert_eq!(at, Vec2::ZERO);
        assert!((hands.wide("0", Hand::Black, 2048.0) - 1303.0 - AIR * 2048.0).abs() < 0.01);
    }

    #[test]
    fn a_letter_that_is_missing_comes_from_the_other_font() {
        let (mut fonts, book, bold) = family();
        assert!(fonts.shape("a\u{20ac}b", book).letters.iter().any(|it| it.id == 0));
        fonts.fall_back(Some(bold));
        let row = fonts.shape("a\u{20ac}b", book);
        assert_eq!(row.letters.iter().map(|it| it.font).collect::<Vec<_>>(), [book, bold, book]);
        assert!(row.letters.iter().all(|it| it.id != 0));
        assert!(row.letters.windows(2).all(|it| it[0].at.x < it[1].at.x));
        let wide = fonts.wide("a", book, 1.0) + fonts.wide("\u{20ac}", bold, 1.0) + fonts.wide("b", book, 1.0);
        assert!((row.wide - wide).abs() < 1e-4);
        // A copy has the same numbers, also when it goes on by itself.
        let mut copy = fonts.clone();
        copy.add(fonts.bytes(book).to_vec()).unwrap();
        assert!(copy.follows(&fonts) && !fonts.follows(&copy) && !Fonts::empty().follows(&fonts));
    }

    #[test]
    fn a_place_turns_around_its_point() {
        let place = Place::turned(vec2(10.0, 20.0), std::f32::consts::FRAC_PI_2, Vec2::splat(2.0));
        assert!(place.turn.transform_point2(vec2(10.0, 20.0)).distance(vec2(10.0, 20.0)) < 1e-4);
        // Clockwise on a screen, where y points down: what lay on the right lies below.
        assert!(place.turn.transform_point2(vec2(11.0, 20.0)).distance(vec2(10.0, 22.0)) < 1e-4);
        let (one, two) = (Rect::new(Vec2::ZERO, Vec2::splat(4.0)), Rect::new(Vec2::splat(6.0), Vec2::splat(9.0)));
        assert_eq!(one.within(&two).size(), Vec2::ZERO);
    }
}
