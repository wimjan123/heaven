//! Which key does what, and how each is called on the screen. A key goes by its place on the keyboard, as the window calls it
//! (`KeyW`), and shows what is printed on it. Buttons of the mouse are keys as well (`MouseRight`).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::pad::Make;

/// Everything in the game that somebody can put on another key.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub enum Does {
    Ahead,
    Back,
    Left,
    Right,
    Run,
    Jump,
    Crouch,
    Use,
}

impl Does {
    pub const ALL: [Self; 8] = [Self::Ahead, Self::Back, Self::Left, Self::Right, Self::Run, Self::Jump, Self::Crouch, Self::Use];

    pub fn says(self) -> &'static str {
        match self {
            Self::Ahead => "Move forward",
            Self::Back => "Move back",
            Self::Left => "Move left",
            Self::Right => "Move right",
            Self::Run => "Run",
            Self::Jump => "Jump",
            Self::Crouch => "Crouch",
            Self::Use => "Interact",
        }
    }

    fn standard(self) -> &'static str {
        match self {
            Self::Ahead => "KeyW",
            Self::Back => "KeyS",
            Self::Left => "KeyA",
            Self::Right => "KeyD",
            Self::Run => "ShiftLeft",
            Self::Jump => "Space",
            Self::Crouch => "KeyC",
            Self::Use => "KeyE",
        }
    }

    /// Does the same, until somebody gives that key something else to do.
    fn also(self) -> &'static str {
        match self {
            Self::Ahead => "ArrowUp",
            Self::Back => "ArrowDown",
            Self::Left => "ArrowLeft",
            Self::Right => "ArrowRight",
            Self::Run => "ShiftRight",
            _ => "",
        }
    }
}

/// Something that he can press, whichever key that is for him.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Press {
    Use,
    /// An answer, a stop or something in his pocket, from 1.
    Number(usize),
    Menu,
    /// Put away what he reads.
    Shut,
}

/// The keys as he likes them.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Keys {
    /// Only what differs from the standard.
    own: BTreeMap<Does, String>,
    /// What is printed on keys that say something else than on an American keyboard.
    prints: BTreeMap<String, String>,
}

impl Keys {
    pub fn key(&self, does: Does) -> &str {
        self.own.get(&does).map_or(does.standard(), String::as_str)
    }

    /// Everything that happens with this key.
    pub fn does(&self, code: &str) -> Vec<Does> {
        let own: Vec<Does> = Does::ALL.into_iter().filter(|it| self.key(*it) == code).collect();
        if own.is_empty() { Does::ALL.into_iter().filter(|it| it.also() == code).collect() } else { own }
    }

    /// Puts something on another key. Some keys are always the same, and then this says why.
    pub fn set(&mut self, does: Does, code: &str) -> Result<(), &'static str> {
        if code == "Escape" || code == "F10" || code == "F11" {
            return Err("This key cannot be changed.");
        }
        if code.strip_prefix("Digit").or(code.strip_prefix("Numpad")).is_some_and(|it| matches!(it.parse(), Ok(1..=9))) {
            return Err("Keys 1 to 9 are for answers.");
        }
        if code.starts_with("Super") || code == "PrintScreen" || code.starts_with("Unidentified") {
            return Err("Your computer uses this key itself.");
        }
        if code == does.standard() {
            self.own.remove(&does);
        } else {
            self.own.insert(does, code.into());
        }
        Ok(())
    }

    /// Everything else that is on the same key.
    pub fn clashes(&self, does: Does) -> Vec<Does> {
        Does::ALL.into_iter().filter(|it| *it != does && self.key(*it) == self.key(does)).collect()
    }

    /// The keys as they were written down, each by itself. What nobody knows here is left out, and so is a key that the game needs.
    pub(crate) fn read(from: &Value) -> Self {
        let mut made = Self::default();
        let part = |name: &str| from.get(name).and_then(Value::as_object).cloned().unwrap_or_default();
        for (name, code) in part("own") {
            if let (Ok(does), Some(code)) = (Does::deserialize(Value::String(name)), code.as_str().filter(|it| !it.is_empty())) {
                made.set(does, code).ok();
            }
        }
        for (code, printed) in part("prints") {
            made.learn(&code, printed.as_str().unwrap_or_default());
        }
        made
    }

    pub fn is_standard(&self) -> bool {
        self.own.is_empty()
    }

    pub fn reset(&mut self) {
        self.own.clear();
    }

    /// Somebody pressed this key, and this is what it says without Shift or another key beside it. True when that is news.
    pub fn learn(&mut self, code: &str, printed: &str) -> bool {
        let printed = printed.trim().to_uppercase();
        let one = printed.chars().count() == 1 && !printed.chars().any(char::is_control);
        // Only for keys that are for letters and signs. Space or Shift are called the same everywhere.
        if !one || !(code.starts_with("Key") || SIGNS.iter().any(|it| it.0 == code)) || self.name(code) == printed {
            return false;
        }
        if plain(code) == printed {
            self.prints.remove(code)
        } else {
            self.prints.insert(code.into(), printed)
        };
        true
    }

    pub fn name(&self, code: &str) -> String {
        self.prints.get(code).cloned().unwrap_or_else(|| plain(code))
    }

    /// How something to press is called.
    pub fn label(&self, press: Press) -> String {
        match press {
            Press::Use | Press::Shut => self.name(self.key(Does::Use)),
            Press::Number(number) => number.to_string(),
            Press::Menu => "Esc".into(),
        }
    }
}

/// How everything he can press is called in this picture: a key, or a button of the controller in his hands.
#[derive(Clone, Copy, Debug)]
pub struct Signs<'a> {
    pub keys: &'a Keys,
    pub pad: Option<Make>,
    /// The number that a controller or the arrows stand on, from 1, and 0 for none.
    pub picked: usize,
}

impl Signs<'_> {
    pub fn label(&self, press: Press) -> String {
        match (self.pad, press) {
            (Some(make), _) => make.press(press, self.picked).into(),
            // What he stands on takes the key that uses things, and below nine there are only the arrows.
            (None, Press::Number(number)) if number == self.picked => self.keys.label(Press::Use),
            (None, Press::Number(10..)) => "↓".into(),
            (None, _) => self.keys.label(press),
        }
    }

    /// What he walks with, or steers, and what he looks around with.
    pub fn moves(&self) -> [String; 2] {
        match self.pad {
            Some(_) => ["Left stick".into(), "Right stick".into()],
            None => [[Does::Ahead, Does::Left, Does::Back, Does::Right].map(|it| self.keys.name(self.keys.key(it))).join(" "), "Mouse".into()],
        }
    }

    /// How much blood its coffin holds. It shows which one is chosen.
    pub fn full(&self, press: Press) -> f32 {
        if press == Press::Number(self.picked) { 1.0 } else { 0.0 }
    }
}

/// Keys with a sign on them, on an American keyboard.
const SIGNS: [(&str, &str); 12] = [
    ("Backquote", "`"),
    ("Minus", "-"),
    ("Equal", "="),
    ("BracketLeft", "["),
    ("BracketRight", "]"),
    ("Backslash", "\\"),
    ("Semicolon", ";"),
    ("Quote", "'"),
    ("Comma", ","),
    ("Period", "."),
    ("Slash", "/"),
    ("IntlBackslash", "<"),
];
const NAMES: [(&str, &str); 20] = [
    ("ShiftLeft", "Shift"),
    ("ShiftRight", "Right Shift"),
    ("ControlLeft", "Ctrl"),
    ("ControlRight", "Right Ctrl"),
    ("AltLeft", "Alt"),
    ("AltRight", "Right Alt"),
    ("CapsLock", "Caps Lock"),
    ("ArrowUp", "Up"),
    ("ArrowDown", "Down"),
    ("ArrowLeft", "Left"),
    ("ArrowRight", "Right"),
    ("MouseLeft", "Left mouse"),
    ("MouseRight", "Right mouse"),
    ("MouseMiddle", "Mouse wheel"),
    ("MouseBack", "Mouse 4"),
    ("MouseForward", "Mouse 5"),
    ("PageUp", "Page Up"),
    ("PageDown", "Page Down"),
    ("Escape", "Esc"),
    ("Digit0", "0"),
];

/// A key as an American keyboard has it.
fn plain(code: &str) -> String {
    if let Some((_, name)) = SIGNS.iter().chain(&NAMES).find(|it| it.0 == code) {
        return (*name).into();
    }
    if let Some(letter) = code.strip_prefix("Key") {
        return letter.into();
    }
    spaced(&code.replace("Numpad", "Num"))
}

/// `BlueRoom` as somebody reads it.
pub fn spaced(name: &str) -> String {
    let letters: Vec<char> = name.chars().collect();
    let mut out = String::new();
    for (at, letter) in letters.iter().enumerate() {
        if at > 0 && letter.is_uppercase() && (letters[at - 1].is_lowercase() || letters.get(at + 1).is_some_and(|it| it.is_lowercase())) {
            out.push(' ');
        }
        out.push(*letter);
    }
    out
}
