//! A picture that the processor paints: one colour with lines of words on it. It needs no shader and no card, so a window can show it
//! while everything else is still being made.

use glam::Vec2;
use heaven_asset::ui::{Fonts, Hand};
use swash::{
    FontRef,
    scale::{Render, ScaleContext, Source},
    zeno::{Format, Vector},
};

pub struct Still {
    fonts: Fonts,
    scale: ScaleContext,
    size: [u32; 2],
    ground: [u8; 3],
    pixels: Vec<u8>,
}

impl Still {
    pub fn new(fonts: Fonts) -> Self {
        Self { fonts, scale: ScaleContext::new(), size: [0; 2], ground: [0; 3], pixels: Vec::new() }
    }

    /// An empty picture. Colours are as the screen shows them, from 0 to 255.
    pub fn begin(&mut self, size: [u32; 2], ground: [u8; 3]) {
        (self.size, self.ground) = (size, ground);
        self.pixels.clear();
        self.pixels.resize(size[0] as usize * size[1] as usize * 4, 255);
        self.pixels.chunks_exact_mut(4).for_each(|it| it[..3].copy_from_slice(&ground));
    }

    /// A line of words around this point, in letters of `em` pixels, or smaller when the picture is too narrow. `much` is 0 for words
    /// that nobody sees.
    pub fn line(&mut self, text: &str, hand: Hand, em: f32, middle: Vec2, ink: [u8; 3], much: f32) {
        let row = self.fonts.shape(text, hand);
        let em = em.min(self.size[0] as f32 * 0.9 / row.wide.max(0.01));
        let from = middle.x - row.wide * em / 2.0;
        for glyph in &row.letters {
            let Some(font) = FontRef::from_index(self.fonts.bytes(glyph.font), 0) else { continue };
            let pen = Vec2::new(from, middle.y) + glyph.at * em;
            let whole = pen.floor();
            let mut scaler = self.scale.builder(font).size(em).build();
            let made = Render::new(&[Source::Outline]).format(Format::Alpha).offset(Vector::new(pen.x - whole.x, 0.0)).render(&mut scaler, glyph.id);
            let Some(made) = made.filter(|it| it.placement.width > 0) else { continue };
            let (left, top) = (whole.x as i32 + made.placement.left, whole.y as i32 - made.placement.top);
            for (y, row) in made.data.chunks_exact(made.placement.width as usize).enumerate() {
                for (x, covers) in row.iter().enumerate() {
                    let (Ok(x), Ok(y)) = (u32::try_from(left + x as i32), u32::try_from(top + y as i32)) else { continue };
                    if x >= self.size[0] || y >= self.size[1] {
                        continue;
                    }
                    let at = (y as usize * self.size[0] as usize + x as usize) * 4;
                    let share = f32::from(*covers) / 255.0 * much.clamp(0.0, 1.0);
                    for (under, over) in self.pixels[at..at + 3].iter_mut().zip(ink) {
                        *under = (f32::from(*under) + (f32::from(over) - f32::from(*under)) * share).round() as u8;
                    }
                }
            }
        }
    }

    /// Red, green, blue and 255 for each pixel, from the upper left.
    pub fn pixels(&self) -> &[u8] {
        &self.pixels
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn words_that_do_not_fit_stay_in_the_picture() {
        let mut still = Still::new(Fonts::empty());
        still.begin([40, 20], [5, 6, 7]);
        still.line("no letters at all", Hand::Reading, 16.0, Vec2::new(20.0, 10.0), [255; 3], 1.0);
        assert_eq!(still.pixels().len(), 40 * 20 * 4);
        assert_eq!(still.pixels()[..4], [5, 6, 7, 255]);
    }
}
