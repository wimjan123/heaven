//! Everything the game writes over the picture while a scene plays.

use glam::{Vec2, vec2};
use heaven_asset::{Fonts, Hand, Rect, Stroke};
use heaven_scene::plan::Title;

use crate::{
    answers::{Sight, Stay},
    ink::{BONE, Pen, ROSE, soft, stand, with},
    keys::{Press, Signs},
};

/// Letters of a caption as a share of its line, and of everything around it as a share of those.
const LETTER: f32 = 0.9;
const SMALL: f32 = 0.78;
/// Where the lowest caption ends, as a share of the height.
const BOTTOM: f32 = 0.95;
/// Seconds that something takes to come and go.
const FADE: f32 = 0.18;
const QUICK: f32 = 0.12;

/// The screen somebody plays on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Page {
    /// In pixels.
    pub size: Vec2,
    /// The height of one line of a caption, as a share of the height of the picture. None when he wants no captions.
    pub caption: Option<f32>,
}

impl Page {
    /// The height of a line for everything that is not a caption.
    fn line(&self) -> f32 {
        self.caption.unwrap_or(crate::settings::Captions::Normal.line())
    }

    /// The size of the letters in pixels.
    pub fn em(&self) -> f32 {
        LETTER * self.line() * self.size.y
    }

    /// Where the highest caption begins.
    pub fn foot(&self) -> f32 {
        (BOTTOM - 2.0 * self.line()) * self.size.y
    }
}

/// What there is to say about this moment.
#[derive(Clone, Copy, Debug, Default)]
pub struct Now<'a> {
    pub line: Option<Line<'a>>,
    pub choice: Option<Choice<'a>>,
    /// The head of everybody in the picture, in pixels.
    pub faces: &'a [Rect],
    /// How far the picture has gone to black.
    pub dark: f32,
    /// Something stands in front of the scene that has words of its own.
    pub covered: bool,
    /// Keys, and what they do.
    pub hints: &'a [Hint<'a>],
    /// What the player's own character thinks, and how much of it is there.
    pub thought: Option<(&'a str, f32)>,
}

#[derive(Debug)]
pub struct Hint<'a> {
    pub key: String,
    pub text: &'a str,
    pub full: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Line<'a> {
    pub id: &'a str,
    /// None while the player does not know how she is called.
    pub name: Option<&'a str>,
    pub text: &'a str,
}

#[derive(Clone, Copy, Debug)]
pub struct Choice<'a> {
    pub id: &'a str,
    /// In the order of his keys: the first is 1.
    pub answers: &'a [&'a str],
}

/// Answers that are on the screen, or on their way out.
struct Asked {
    id: String,
    rows: Vec<String>,
    stay: Stay,
    block: Rect,
    em: f32,
    much: f32,
}

pub struct Screen {
    pub fonts: Fonts,
    /// The line that is on, and how far it is there.
    said: Option<(String, f32)>,
    asked: Option<Asked>,
    hinted: f32,
    /// Seconds since the first picture.
    clock: f64,
}

impl Screen {
    pub fn new(fonts: Fonts) -> Self {
        Self { fonts, said: None, asked: None, hinted: 0.0, clock: 0.0 }
    }

    /// The strokes of one picture, `passed` seconds after the last one.
    pub fn draw<'a>(&mut self, page: &Page, now: &Now, signs: &Signs, titles: impl Iterator<Item = (&'a Title, f32)>, passed: f32, out: &mut Vec<Stroke>) {
        self.clock += f64::from(passed);
        let whole = Rect::new(Vec2::ZERO, page.size);
        if now.dark > 0.0 {
            out.push(Stroke::Plain { rect: whole, ink: [0.0, 0.0, 0.0, now.dark] });
        }
        for (title, much) in titles {
            self.title(page, title, much, out);
        }
        self.say(page, now.line, passed, out);
        if now.covered {
            return;
        }
        self.ask(page, now, signs, passed, out);
        if let Some((text, much)) = now.thought {
            self.think(page, text, much, out);
        }
        self.hint(page, now.hints, passed, out);
    }

    fn title(&mut self, page: &Page, title: &Title, much: f32, out: &mut Vec<Stroke>) {
        // As wide as the words need, and never wider than the picture.
        let hand = Hand::Black;
        let (above, below) = self.fonts.reach(hand);
        let mut em = title.size * page.size.y / (above + below);
        let gaps = title.text.chars().count().saturating_sub(1) as f32;
        let wide = |fonts: &mut Fonts, em: f32| fonts.wide(&title.text, hand, em) + title.apart * em * gaps;
        em *= (0.94 * page.size.x / wide(&mut self.fonts, em).max(1.0)).min(1.0);
        let size = vec2(wide(&mut self.fonts, em), (above + below) * em);
        let at = Vec2::from(title.middle) * page.size - size / 2.0 + vec2(0.0, above * em);
        let [red, green, blue] = title.color.map(shown);
        out.push(Stroke::Text { text: title.text.clone(), hand, em, at, apart: title.apart, shadow: false, ink: [red, green, blue, much] });
    }

    fn say(&mut self, page: &Page, line: Option<Line>, passed: f32, out: &mut Vec<Stroke>) {
        let (Some(line), Some(_)) = (line, page.caption) else {
            self.said = None;
            return;
        };
        let much = match &self.said {
            Some((id, much)) if id == line.id => (much + passed / QUICK).min(1.0),
            _ => passed / QUICK,
        };
        self.said = Some((line.id.into(), much));
        let much = soft(much);
        let mut pen = Pen { fonts: &mut self.fonts, out };
        let em = page.em();
        // The name stands in front of the first line in its own letters and colour, as in an old manuscript.
        let name = line.name.unwrap_or_default();
        let called = if name.is_empty() { 0.0 } else { pen.wide(name, Hand::Black, 1.18 * em) + 0.42 * em };
        let most = (0.62 * page.size.x).min(1.1 * page.size.y);
        let mut rows: Vec<String> = fold(line.text, most, |text, first| if first { called } else { 0.0 } + pen.fonts.wide(text, Hand::Reading, em))
            .into_iter()
            .map(Into::into)
            .collect();
        // Letters never get smaller. On a narrow picture with large ones it takes a row more instead.
        let broad = 0.9 * page.size.x - called;
        if rows.iter().any(|it| pen.fonts.wide(it, Hand::Reading, em) > broad) {
            rows = wrap(line.text, broad, |it| pen.fonts.wide(it, Hand::Reading, em));
        }
        let wide: Vec<f32> = rows.iter().enumerate().map(|(index, row)| if index == 0 { called } else { 0.0 } + pen.wide(row, Hand::Reading, em)).collect();
        let widest = wide.iter().copied().fold(1.0, f32::max);
        let pitch = em / LETTER;
        let (middle, low) = (page.size.x / 2.0, BOTTOM * page.size.y);
        let top = low - pitch * rows.len() as f32;
        let half = widest / 2.0 + 2.0 * em;
        pen.shade(Rect::new(vec2(middle - half, top - 0.8 * em), vec2(middle + half, low + 0.8 * em)), 2.4 * em, 0.5 * much);
        for (index, row) in rows.iter().enumerate() {
            let mut at = vec2(middle - wide[index] / 2.0, stand(top + (index as f32 + 0.5) * pitch, em));
            if index == 0 {
                pen.write(name, Hand::Black, 1.18 * em, at, with(ROSE, much));
                at.x += called;
            }
            pen.write(row, Hand::Reading, em, at, with(BONE, much));
        }
    }

    fn ask(&mut self, page: &Page, now: &Now, signs: &Signs, passed: f32, out: &mut Vec<Stroke>) {
        let wanted = now.choice.filter(|it| !it.answers.is_empty());
        if let Some(choice) = wanted {
            // As large as the subtitles, also for who chose larger ones.
            let em = page.em();
            let wide = choice.answers.iter().map(|it| self.fonts.wide(it, Hand::Reading, em)).fold(0.0, f32::max);
            let block = vec2(wide + 1.4 * em, 1.6 * em * choice.answers.len() as f32);
            // Everything has to fit, whatever a scene writes.
            let foot = page.foot();
            let fit = (0.9 * page.size.x / block.x).min(0.8 * foot / block.y).min(1.0);
            let sight = Sight { picture: page.size, foot, block: block * fit, faces: now.faces.to_vec() };
            let known = self.asked.take().filter(|it| it.id == choice.id);
            let much = known.as_ref().map_or(0.0, |it| it.much);
            let mut stay = known.map(|it| it.stay).filter(|it| it.fits(&sight)).unwrap_or_else(|| Stay::new(&sight, self.clock));
            let spot = stay.follow(&sight, self.clock);
            self.asked = Some(Asked {
                id: choice.id.into(),
                rows: choice.answers.iter().map(|it| (*it).into()).collect(),
                stay,
                block: sight.block(&spot),
                em: em * fit * spot.scale,
                much,
            });
        }
        let Some(asked) = &mut self.asked else { return };
        asked.much = (asked.much + if wanted.is_some() { passed } else { -passed } / FADE).clamp(0.0, 1.0);
        if asked.much <= 0.0 && wanted.is_none() {
            self.asked = None;
            return;
        }
        let (much, em) = (soft(asked.much), asked.em);
        let pitch = asked.block.size().y / asked.rows.len() as f32;
        let mut pen = Pen { fonts: &mut self.fonts, out };
        pen.shade(asked.block.grow(vec2(2.0, 1.2) * em), 3.0 * em, 0.5 * much);
        for (index, row) in asked.rows.iter().enumerate() {
            // They come from the side of his keys, a few pixels.
            let at = asked.block.low + vec2(-0.35 * em * (1.0 - much), (index as f32 + 0.5) * pitch);
            let number = Press::Number(index + 1);
            pen.key_filled(&signs.label(number), at, 1.4 * em, BONE, much, signs.full(number));
            pen.write(row, Hand::Reading, em, vec2(at.x + 1.4 * em, stand(at.y, em)), with(BONE, much));
        }
    }

    /// Where the answers stand in this picture.
    pub fn asked(&self) -> Option<Rect> {
        self.asked.as_ref().map(|it| it.block)
    }

    /// The number of the answer under the mouse, from 1.
    pub fn answer_at(&self, at: Vec2) -> Option<usize> {
        let asked = self.asked.as_ref().filter(|it| it.much >= 1.0 && it.block.holds(at))?;
        Some(((at.y - asked.block.low.y) / asked.block.size().y * asked.rows.len() as f32) as usize + 1)
    }

    /// What she thinks, small in the lower corner, over the lines of the captions so that they never meet.
    fn think(&mut self, page: &Page, text: &str, much: f32, out: &mut Vec<Stroke>) {
        let (em, much) = (0.92 * page.em(), soft(much));
        let mut pen = Pen { fonts: &mut self.fonts, out };
        let rows = wrap(text, 0.3 * page.size.x, |it| pen.fonts.wide(it, Hand::Reading, em));
        let wide = rows.iter().map(|it| pen.fonts.wide(it, Hand::Reading, em)).fold(0.0, f32::max);
        let pitch = em / LETTER;
        let at = vec2(0.045 * page.size.x, page.foot() - pitch * rows.len() as f32);
        pen.shade(Rect::new(at - Vec2::splat(em), at + vec2(wide, pitch * rows.len() as f32) + Vec2::splat(em)), 2.4 * em, 0.5 * much);
        for (index, row) in rows.iter().enumerate() {
            pen.write(row, Hand::Reading, em, vec2(at.x, stand(at.y + (index as f32 + 0.5) * pitch, em)), with(BONE, much));
        }
    }

    /// What he can do, low in the middle.
    fn hint(&mut self, page: &Page, hints: &[Hint<'_>], passed: f32, out: &mut Vec<Stroke>) {
        self.hinted = if hints.is_empty() { 0.0 } else { (self.hinted + passed / FADE).min(1.0) };
        let (em, much) = (SMALL * page.em(), soft(self.hinted));
        let mut pen = Pen { fonts: &mut self.fonts, out };
        let high = 1.5 * em;
        let column = hints.iter().map(|it| pen.key_wide(&it.key, high)).fold(0.0, f32::max);
        let wide = hints.iter().map(|it| pen.wide(it.text, Hand::Reading, em)).fold(0.0, f32::max) + column + 0.45 * em;
        let at = vec2((page.size.x - wide) / 2.0, page.foot() - 1.15 * high * hints.len() as f32);
        if !hints.is_empty() {
            let block = Rect::new(at, at + vec2(wide, 1.15 * high * hints.len() as f32));
            pen.shade(block.grow(vec2(1.6, 0.8) * em), 2.4 * em, 0.5 * much);
        }
        for (index, Hint { key, text, full }) in hints.iter().enumerate() {
            let y = at.y + 1.15 * high * (index as f32 + 0.5);
            let own = pen.key_wide(key, high);
            pen.key_filled(key, vec2(at.x + (column - own) / 2.0, y), high, BONE, much, *full);
            pen.write(text, Hand::Reading, em, vec2(at.x + column + 0.45 * em, stand(y, em)), with(BONE, much));
        }
    }
}

/// From light to a number for the screen, as a colour in the staging is written.
fn shown(light: f32) -> f32 {
    if light <= 0.003_130_8 { light * 12.92 } else { 1.055 * light.powf(1.0 / 2.4) - 0.055 }
}

/// As many lines as it takes, none wider than this.
pub fn wrap(text: &str, most: f32, mut wide: impl FnMut(&str) -> f32) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for word in text.split_whitespace() {
        match out.last_mut() {
            Some(line) if wide(&format!("{line} {word}")) <= most => {
                line.push(' ');
                line.push_str(word);
            }
            _ => out.push(word.into()),
        }
    }
    out
}

/// One line, or two of about the same length. `wide` also gets whether it is the first line, which has the name in front of it.
pub fn fold(text: &str, most: f32, mut wide: impl FnMut(&str, bool) -> f32) -> Vec<&str> {
    if wide(text, true) <= most {
        return vec![text];
    }
    let mut best = None;
    let mut least = f32::INFINITY;
    for (at, _) in text.match_indices(char::is_whitespace) {
        let (upper, lower) = (text[..at].trim_end(), text[at..].trim_start());
        let longest = wide(upper, true).max(wide(lower, false));
        // A new sentence is the better place, as long as it does not leave a stump or a line across the whole picture.
        let cost = longest * if longest <= most && upper.ends_with(['.', '?', '!']) { 0.8 } else { 1.0 };
        if cost < least {
            (best, least) = (Some(vec![upper, lower]), cost);
        }
    }
    best.unwrap_or_else(|| vec![text])
}
