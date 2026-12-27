//! How the game writes over the picture: bone letters with a soft shadow of ink, straight on the picture and without boxes.
//! A key sits in a small coffin. docs/screen.md has the look.

use glam::{Vec2, vec2};
use heaven_asset::{DARK, Fonts, Hand, Ink, Part, Rect, Sign, Stroke};

use crate::pad::{CIRCLE, CROSS, SQUARE, TRIANGLE};

/// Text.
pub const BONE: Ink = shade(0xf0, 0xe8, 0xd9);
/// The only accent.
pub const ROSE: Ink = shade(0xc0, 0x24, 0x41);
/// What matters less.
pub const SILVER: Ink = shade(0xbe, 0xc7, 0xd3);
/// A picture that has not begun.
pub const BLACK: Ink = [0.0, 0.0, 0.0, 1.0];
pub const INK: Ink = [DARK[0], DARK[1], DARK[2], 1.0];

const fn shade(red: u8, green: u8, blue: u8) -> Ink {
    [red as f32 / 255.0, green as f32 / 255.0, blue as f32 / 255.0, 1.0]
}

/// The same colour, with less of it.
pub fn with(ink: Ink, much: f32) -> Ink {
    [ink[0], ink[1], ink[2], ink[3] * much]
}

/// From 0 to 1 without a jump in speed at either end.
pub fn soft(much: f32) -> f32 {
    let much = much.clamp(0.0, 1.0);
    much * much * (3.0 - 2.0 * much)
}

/// The line on which letters stand when they are in the middle of this height.
pub fn stand(middle: f32, em: f32) -> f32 {
    middle + 0.27 * em
}

/// Writes strokes for one picture.
pub struct Pen<'a> {
    pub fonts: &'a mut Fonts,
    pub out: &'a mut Vec<Stroke>,
}

impl Pen<'_> {
    pub fn wide(&mut self, text: &str, hand: Hand, em: f32) -> f32 {
        self.fonts.wide(text, hand, em)
    }

    /// From this point on the line the letters stand on.
    pub fn write(&mut self, text: &str, hand: Hand, em: f32, at: Vec2, ink: Ink) {
        if ink[3] > 0.0 && !text.is_empty() {
            self.out.push(Stroke::Text { text: text.into(), hand, em, at, apart: 0.0, shadow: true, ink });
        }
    }

    /// Dark behind words that fades out before the edge of this box.
    pub fn shade(&mut self, rect: Rect, soft: f32, much: f32) {
        self.out.push(Stroke::Shade { rect, soft, ink: with(INK, much) });
    }

    pub fn key_wide(&mut self, key: &str, high: f32) -> f32 {
        if key.chars().count() < 2 { (0.7 * high).round() } else { (self.wide(key, Hand::Reading, 0.56 * high) + 0.9 * high).round() }
    }

    /// A key in its coffin, from the middle of its left side.
    pub fn key(&mut self, key: &str, left: Vec2, high: f32, ink: Ink, much: f32) {
        self.key_filled(key, left, high, ink, much, 0.0);
    }

    /// The same with blood in it, from the foot up to this share of its height.
    pub fn key_filled(&mut self, key: &str, left: Vec2, high: f32, ink: Ink, much: f32, full: f32) {
        let high = high.round();
        let size = vec2(self.key_wide(key, high), high);
        let at = vec2(left.x.round(), (left.y - high / 2.0).round());
        let rect = Rect::new(at, at + size);
        for (part, ink) in [
            (Part::Shadow, with(INK, 0.5)),
            (Part::Body(1.0), with(INK, 0.55)),
            (Part::Body(full.min(1.0)), with(ROSE, if full > 0.0 { 1.0 } else { 0.0 })),
            (Part::Edge, ink),
        ] {
            if ink[3] <= 0.0 {
                continue;
            }
            self.out.push(Stroke::Coffin { rect, part, ink: with(ink, much) });
        }
        // At the height of its shoulders there is the most room.
        let lies = size.x > size.y;
        let em = if lies { 0.56 } else { 0.6 } * high;
        let middle = at + if lies { vec2(0.45, 0.47) } else { vec2(0.5, 0.43) } * size;
        if let Some((_, sign)) =
            [(CROSS, Sign::Cross), (CIRCLE, Sign::Circle), (SQUARE, Sign::Square), (TRIANGLE, Sign::Triangle)].into_iter().find(|it| it.0 == key)
        {
            let half = Vec2::splat((0.24 * high).round());
            let middle = middle.round();
            self.out.push(Stroke::Sign { rect: Rect::new(middle - half, middle + half), sign, ink: with(ink, much) });
            return;
        }
        let wide = self.wide(key, Hand::Reading, em);
        self.write(key, Hand::Reading, em, vec2(middle.x - wide / 2.0, stand(middle.y, em)), with(ink, much));
    }
}
