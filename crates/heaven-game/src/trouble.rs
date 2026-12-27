//! What is wrong with the files as they lie on the disk now, at the bottom of the picture for whoever is writing them. The game goes on
//! with the last good version, so this is small and gets out of the way as soon as the mistake is gone.

use glam::{Vec2, vec2};
use heaven_asset::{Hand, Rect};

use crate::ink::{BONE, Pen, SILVER};

/// More than this many at once help nobody, and neither do more lines about one.
const MOST: usize = 4;
const LINES: usize = 3;

/// Without the folder that every path begins with.
fn plain(text: &str) -> String {
    let mut out = String::new();
    for word in text.split_inclusive(' ') {
        let own = ["BuildData/", "Config/", "Saved/", "engine/"].iter().filter_map(|it| word.rfind(it)).max();
        out.push_str(own.filter(|_| word.starts_with(['/', '\\']) || word.contains(":\\")).map_or(word, |at| &word[at..]));
    }
    out
}

/// Breaks a text between words, so that no line is wider than this.
fn lines(text: &str, most: f32, wide: &mut dyn FnMut(&str) -> f32) -> Vec<String> {
    let mut out = vec![String::new()];
    for word in text.split_whitespace() {
        let last = out.last_mut().expect("there is always one");
        let longer = if last.is_empty() { word.to_owned() } else { format!("{last} {word}") };
        if last.is_empty() || wide(&longer) <= most { *last = longer } else { out.push(word.into()) }
    }
    out
}

pub fn draw(wrong: &[String], size: Vec2, pen: &mut Pen) {
    if wrong.is_empty() {
        return;
    }
    let em = 0.02 * size.y;
    let mut rows: Vec<(String, bool)> = Vec::new();
    for it in wrong.iter().take(MOST) {
        let text = plain(it);
        let made = lines(&text, 0.6 * size.x, &mut |line| pen.wide(line, Hand::Reading, em));
        rows.extend(made.into_iter().take(LINES).enumerate().map(|(index, it)| (it, index == 0)));
    }
    if wrong.len() > MOST {
        rows.push((format!("and {} more", wrong.len() - MOST), false));
    }
    let high = 1.35 * em;
    let foot = size.y - 1.6 * em;
    let top = foot - high * rows.len() as f32;
    let wide = rows.iter().map(|it| pen.wide(&it.0, Hand::Reading, em)).fold(0.0, f32::max);
    pen.shade(Rect::new(vec2(0.0, top - em), vec2(wide + 3.0 * em, size.y)), 1.2 * em, 0.8);
    for (index, (text, first)) in rows.iter().enumerate() {
        pen.write(text, Hand::Reading, em, vec2(1.2 * em, top + high * (index as f32 + 0.8)), if *first { BONE } else { SILVER });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_mistake_is_told_by_its_own_file() {
        assert_eq!(
            plain("/work/somebody/engine/../BuildData/Air.json: expected `,` at line 4 column 2"),
            "BuildData/Air.json: expected `,` at line 4 column 2"
        );
        assert_eq!(plain("Trade:12: attempt to add nil"), "Trade:12: attempt to add nil");
        assert_eq!(lines("one two three", 7.0, &mut |it| it.len() as f32), ["one two", "three"]);
    }
}
