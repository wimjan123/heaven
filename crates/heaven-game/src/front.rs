//! The debug screen on F10, which stands in front of the game while it stands still. The pause screen is in [`crate::menu`].

use glam::{Vec2, vec2};
use heaven_asset::{Hand, Rect, Stroke};

use crate::{
    game::Key,
    ink::{BONE, INK, Pen, ROSE, SILVER, stand, with},
};

/// What a row does when somebody picks it.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    /// Look at the moments of this scene.
    Show(String),
    /// Go there. Without a moment it begins at the start.
    Go {
        scene: String,
        at: Option<String>,
    },
    /// Stand on a named spot, or move the free camera there when directed.
    Spot {
        place: String,
        spot: String,
    },
    /// Move beside a person currently in the scene.
    Beside(String),
    /// Remember this tag, or forget it.
    Fact(String),
    /// Clear all facts and finished scenes.
    Forget,
    /// Mark this scene as finished, or not finished.
    Over(String),
    /// Change playback speed (0 cycles, -1/+1 steps).
    Speed,
    /// Freeze or resume scene simulation while keeping free camera active.
    Freeze,
    /// Enter or exit free camera mode.
    Fly,
    /// Toggle frame timings, telemetry HUD and file warnings.
    Times,
    /// Skip the current line, waiting cue, or choice.
    Skip,
    /// Seek relative seconds along the current scene strip.
    Seek(f64),
    /// Restart the current scene from the beginning.
    Restart,
    /// Jump to the next scene in story order.
    NextScene(String),
    /// Keep this moment as a quick debug checkpoint, or restore it.
    Keep,
    Back,
    /// Print current coordinates and scene state to stdout.
    Where,
    /// Informational row with no action.
    None,
}

#[derive(Clone, Debug)]
pub struct Row {
    pub text: String,
    /// What a setting is at now, or when something happens.
    pub note: String,
    pub act: Act,
    /// It is the one that is on now.
    pub here: bool,
}

impl Row {
    pub fn new(text: impl Into<String>, note: impl Into<String>, act: Act) -> Self {
        Self { text: text.into(), note: note.into(), act, here: false }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Page {
    Scenes,
    Places,
    People,
    Memory,
    Tools,
}

impl Page {
    pub fn title(self) -> &'static str {
        PAGES.iter().find(|(page, _)| *page == self).map_or("Debug", |(_, name)| *name)
    }
}

const PAGES: [(Page, &str); 5] =
    [(Page::Scenes, "Scenes"), (Page::Places, "Places"), (Page::People, "People"), (Page::Memory, "Memory"), (Page::Tools, "Tools")];

/// What a key did to the debug screen in front.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Turned {
    /// It stays as it is, or with another row chosen.
    Stays,
    Shut,
    /// Somebody picked the row that is chosen.
    Picks,
    /// Left or right arrow on the chosen row.
    Turns(i64),
}

/// A tabbed, searchable debug list with one row chosen.
pub struct Front {
    pub page: Page,
    pub chosen: usize,
    /// What somebody typed to filter the current page.
    pub search: String,
    /// The scene whose moments are listed on the Scenes page.
    pub scene: String,
    /// Feedback from the last debug action or failure.
    pub status: String,
    /// Scenes that had a solved plan on disk when the debug screen opened.
    pub planned: std::collections::BTreeSet<String>,
    /// The first row of a long list that can be seen.
    first: usize,
    /// Where the rows and the page tabs were in the last picture.
    places: Vec<(Rect, usize)>,
    pages: Vec<(Rect, Page)>,
}

impl Front {
    pub fn new(page: Page, scene: &str) -> Self {
        Self {
            page,
            chosen: 0,
            search: String::new(),
            scene: scene.into(),
            status: String::new(),
            planned: Default::default(),
            first: 0,
            places: Vec::new(),
            pages: Vec::new(),
        }
    }

    /// Moves the selection up or down, clamping at both ends.
    pub fn step(&mut self, by: i64, count: usize) {
        self.chosen = (self.chosen as i64 + by).clamp(0, count.max(1) as i64 - 1) as usize;
    }

    /// Somebody pressed a key while this stands in front, with so many rows in it.
    pub fn press(&mut self, key: Key, rows: usize) -> Turned {
        match key {
            Key::Escape | Key::Debug | Key::Shut => return Turned::Shut,
            Key::Up => {
                self.status.clear();
                self.step(-1, rows);
            }
            Key::Down => {
                self.status.clear();
                self.step(1, rows);
            }
            Key::Far(by) => {
                self.status.clear();
                self.step(by * 15, rows);
            }
            Key::Left => return Turned::Turns(-1),
            Key::Right => return Turned::Turns(1),
            Key::Tab => self.turn(1),
            Key::Before => self.turn(PAGES.len() - 1),
            Key::Back => {
                self.search.pop();
                (self.chosen, self.first) = (0, 0);
            }
            Key::Letter(letter) => {
                self.search.push(letter);
                (self.chosen, self.first) = (0, 0);
            }
            Key::Enter => return Turned::Picks,
            _ => {}
        }
        Turned::Stays
    }

    pub fn turn(&mut self, by: usize) {
        let at = PAGES.iter().position(|(it, _)| *it == self.page).unwrap_or(0);
        self.open(PAGES[(at + by) % PAGES.len()].0);
    }

    pub fn open(&mut self, page: Page) {
        (self.page, self.chosen, self.first) = (page, 0, 0);
        self.status.clear();
    }

    /// The mouse is here now. Chooses the row under it.
    pub fn point(&mut self, at: Vec2) {
        if let Some((_, row)) = self.places.iter().find(|(rect, _)| rect.holds(at)) {
            self.chosen = *row;
        }
    }

    /// Somebody clicked. True when it was on a row, which is chosen now.
    pub fn click(&mut self, at: Vec2) -> bool {
        if let Some(page) = self.pages.iter().find(|(rect, _)| rect.holds(at)).map(|(_, page)| *page) {
            self.open(page);
            return false;
        }
        let row = self.places.iter().find(|(rect, _)| rect.holds(at)).map(|(_, row)| *row);
        self.chosen = row.unwrap_or(self.chosen);
        row.is_some()
    }

    pub fn draw(&mut self, size: Vec2, summary: &str, rows: &[Row], pen: &mut Pen) {
        self.places.clear();
        self.pages.clear();
        self.chosen = self.chosen.min(rows.len().saturating_sub(1));
        let em = (0.022 * size.y).clamp(13.0, 26.0);
        let (low, high) = (vec2(0.045, 0.04) * size, vec2(0.955, 0.96) * size);
        let width = high.x - low.x;

        pen.out.push(Stroke::Plain { rect: Rect::new(Vec2::ZERO, size), ink: with(INK, 0.91) });

        // Top bar: F10 badge, page tabs, and search field on the right.
        let bar_mid = low.y + 0.9 * em;
        let badge_h = 1.45 * em;
        pen.key("F10", vec2(low.x, bar_mid), badge_h, ROSE, 1.0);
        let mut x = low.x + pen.key_wide("F10", badge_h) + 1.3 * em;
        for (it, name) in PAGES {
            let active = it == self.page;
            let hand = if active { Hand::Black } else { Hand::Reading };
            let tab_em = if active { 1.22 } else { 1.16 } * em;
            let wide = pen.wide(name, hand, tab_em);
            let ink = if active { ROSE } else { SILVER };
            pen.write(name, hand, tab_em, vec2(x, stand(bar_mid, tab_em)), ink);
            if active {
                pen.out.push(Stroke::Plain { rect: Rect::new(vec2(x, bar_mid + 0.72 * em), vec2(x + wide, bar_mid + 0.88 * em)), ink: ROSE });
            }
            self.pages.push((Rect::new(vec2(x - 0.4 * em, low.y - 0.2 * em), vec2(x + wide + 0.4 * em, low.y + 2.0 * em)), it));
            x += wide + 1.65 * em;
        }

        let search_room = (high.x - x - 0.8 * em).max(0.0);
        if search_room > 7.0 * em {
            let box_w = search_room.min(20.0 * em);
            let box_low = vec2(high.x - box_w, low.y + 0.1 * em);
            let box_high = vec2(high.x, low.y + 1.75 * em);
            let fill = if self.search.is_empty() { with(SILVER, 0.08) } else { with(ROSE, 0.16) };
            pen.out.push(Stroke::Plain { rect: Rect::new(box_low, box_high), ink: fill });
            let label = if self.search.is_empty() { "Type to search".into() } else { format!("{}|", self.search) };
            let shown = fit(&label, box_w - 1.0 * em, |text| pen.wide(text, Hand::Reading, em));
            let ink = if self.search.is_empty() { with(SILVER, 0.55) } else { BONE };
            pen.write(&shown, Hand::Reading, em, vec2(box_low.x + 0.5 * em, stand(bar_mid, em)), ink);
        }

        // Live state summary + scroll counter.
        let info_em = 0.86 * em;
        let info_y = low.y + 2.55 * em;
        let divider_y = low.y + 3.05 * em;
        let has_status = !self.status.is_empty();
        let footer_top = high.y - if has_status { 3.1 } else { 1.65 } * em;
        let top = divider_y + 0.45 * em;
        let pitch = 1.62 * em;
        let fits = ((footer_top - top) / pitch).floor().max(1.0) as usize;
        let min_first = (self.chosen + 3).saturating_sub(fits);
        let max_first = self.chosen.saturating_sub(2);
        self.first = self.first.max(min_first).min(max_first).min(rows.len().saturating_sub(fits));
        let end = (self.first + fits).min(rows.len());

        let count_text = if rows.len() > fits {
            format!("{}-{} / {}", self.first + 1, end, rows.len())
        } else if rows.len() == 1 {
            "1 item".into()
        } else {
            format!("{} items", rows.len())
        };
        let count_w = pen.wide(&count_text, Hand::Reading, info_em);
        pen.write(&count_text, Hand::Reading, info_em, vec2(high.x - count_w, info_y), with(SILVER, 0.7));
        let summary_fit = fit(summary, (width - count_w - 1.5 * em).max(4.0 * em), |text| pen.wide(text, Hand::Reading, info_em));
        pen.write(&summary_fit, Hand::Reading, info_em, vec2(low.x, info_y), with(SILVER, 0.88));
        pen.out.push(Stroke::Plain { rect: Rect::new(vec2(low.x, divider_y), vec2(high.x, divider_y + 1.0)), ink: with(SILVER, 0.22) });

        // Dynamic left note column width so labels and row text never collide.
        let mut note_col = 6.2 * em;
        for row in rows.iter().skip(self.first).take(fits) {
            if !row.note.is_empty() {
                note_col = note_col.max(pen.wide(&row.note, Hand::Reading, em));
            }
        }
        note_col = note_col.min(0.28 * width);
        let text_x = low.x + note_col + 1.2 * em;
        let text_room = (high.x - text_x - 0.6 * em).max(4.0 * em);

        for (line, (index, row)) in rows.iter().enumerate().skip(self.first).take(fits).enumerate() {
            let y = top + pitch * line as f32;
            let row_rect = Rect::new(vec2(low.x, y), vec2(high.x, y + pitch));
            let selected = index == self.chosen;
            if selected {
                pen.out.push(Stroke::Plain { rect: row_rect, ink: with(ROSE, 0.2) });
                pen.out.push(Stroke::Plain { rect: Rect::new(vec2(low.x, y), vec2(low.x + 3.0, y + pitch)), ink: ROSE });
            }
            let base = stand(y + pitch / 2.0, em);
            let note_ink = if selected || row.here { BONE } else { with(SILVER, 0.78) };
            let text_ink = if row.act == Act::None {
                with(SILVER, 0.55)
            } else if selected || row.here {
                BONE
            } else {
                with(BONE, 0.88)
            };
            let note_hand = if selected { Hand::Black } else { Hand::Reading };
            let note_fit = fit(&row.note, note_col, |text| pen.wide(text, note_hand, em));
            let text_fit = fit(&row.text, text_room, |text| pen.wide(text, Hand::Reading, em));
            pen.write(&note_fit, note_hand, em, vec2(low.x + 0.5 * em, base), note_ink);
            pen.write(&text_fit, Hand::Reading, em, vec2(text_x, base), text_ink);
            self.places.push((row_rect, index));
        }

        // Bottom divider, optional action status, and key hints.
        pen.out.push(Stroke::Plain { rect: Rect::new(vec2(low.x, footer_top), vec2(high.x, footer_top + 1.0)), ink: with(SILVER, 0.22) });
        if has_status {
            let status_fit = fit(&self.status, width, |text| pen.wide(text, Hand::Reading, info_em));
            pen.write(&status_fit, Hand::Reading, info_em, vec2(low.x, footer_top + 1.2 * em), BONE);
        }
        let hints = "Tab / Shift+Tab  Page    Up / Down  Move    Left / Right  Change    Enter  Select    Type  Search    F10 / Esc  Close";
        let hint_em = 0.8 * em;
        let hint_fit = fit(hints, width, |text| pen.wide(text, Hand::Reading, hint_em));
        pen.write(&hint_fit, Hand::Reading, hint_em, vec2(low.x, high.y - 0.2 * em), with(SILVER, 0.65));
    }

    /// Whether a row stays in the list with what was typed.
    pub fn fits(&self, text: &str) -> bool {
        let text = text.to_lowercase();
        self.search.to_lowercase().split_whitespace().all(|word| text.contains(word))
    }
}

/// Truncates `text` with an ellipsis if it exceeds `most` pixels.
fn fit(text: &str, most: f32, mut wide: impl FnMut(&str) -> f32) -> String {
    if text.is_empty() || wide(text) <= most {
        return text.to_owned();
    }
    let dots = "...";
    let dots_w = wide(dots);
    if dots_w >= most {
        return String::new();
    }
    let mut end = 0;
    for (idx, ch) in text.char_indices() {
        let next = idx + ch.len_utf8();
        if wide(&text[..next]) + dots_w > most {
            break;
        }
        end = next;
    }
    format!("{}{dots}", text[..end].trim_end())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_matches_all_words_case_insensitively() {
        let mut front = Front::new(Page::Scenes, "First");
        assert!(front.fits("Anything here"));
        front.search = "first door".into();
        assert!(front.fits("First: Go to the door"));
        assert!(!front.fits("First: Look at the table"));
    }

    #[test]
    fn navigation_tabs_and_typing_work() {
        let mut front = Front::new(Page::Scenes, "First");
        assert_eq!(front.press(Key::Down, 5), Turned::Stays);
        assert_eq!(front.chosen, 1);
        assert_eq!(front.press(Key::Left, 5), Turned::Turns(-1));
        assert_eq!(front.press(Key::Right, 5), Turned::Turns(1));
        assert_eq!(front.press(Key::Tab, 5), Turned::Stays);
        assert_eq!(front.page, Page::Places);
        assert_eq!(front.press(Key::Before, 5), Turned::Stays);
        assert_eq!(front.page, Page::Scenes);
        front.press(Key::Letter('a'), 5);
        front.press(Key::Letter('b'), 5);
        assert_eq!(front.search, "ab");
        front.press(Key::Back, 5);
        assert_eq!(front.search, "a");
        assert_eq!(front.press(Key::Enter, 5), Turned::Picks);
        assert_eq!(front.press(Key::Debug, 5), Turned::Shut);
        assert_eq!(front.press(Key::Escape, 5), Turned::Shut);
    }

    #[test]
    fn long_text_is_truncated_with_ellipsis() {
        let out = fit("Hello world from a long line", 10.0, |it| it.chars().count() as f32);
        assert_eq!(out, "Hello w...");
        assert_eq!(fit("Short", 10.0, |it| it.chars().count() as f32), "Short");
    }

    #[test]
    fn drawing_in_a_very_small_window_never_panics() {
        let rows: Vec<Row> = (0..12).map(|i| Row::new(format!("Row {i}"), "note", Act::None)).collect();
        for height in [40.0, 60.0, 120.0, 184.0, 210.0] {
            for with_status in [false, true] {
                let mut front = Front::new(Page::Tools, "First");
                front.chosen = 6;
                if with_status {
                    front.status = "Status message".into();
                }
                let mut fonts = heaven_asset::Fonts::empty();
                let mut strokes = Vec::new();
                front.draw(vec2(320.0, height), "Summary", &rows, &mut Pen { fonts: &mut fonts, out: &mut strokes });
                assert!(!strokes.is_empty());
            }
        }
    }
}
