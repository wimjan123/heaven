//! What somebody remembers, and questions about it.

use std::{
    collections::BTreeSet,
    ops::Bound::{Included, Unbounded},
};

use serde::{Deserialize, Serialize};

/// The player took long over his last answer. It is only true until the next one.
pub const HESITATED: &str = "Talk.Hesitated";
/// In front of the name of an answer that can be given only once. It is true until the scene is over.
pub const TOOK: &str = "Talk.Took.";

/// Tags such as `Memory.Keeper.WhoSentHim.Froze`.
#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Facts(BTreeSet<String>);

impl Facts {
    pub fn learn(&mut self, tag: &str) {
        if !self.0.contains(tag) {
            self.0.insert(tag.into());
        }
    }

    pub fn forget(&mut self, tag: &str) {
        self.0.remove(tag);
    }

    /// Whether this is known, or anything below it. `Memory.Keeper.Name` is known after any name.
    pub fn know(&self, tag: &str) -> bool {
        self.0
            .range::<str, _>((Included(tag), Unbounded))
            .take_while(|known| known.starts_with(tag))
            .any(|known| known.len() == tag.len() || known[tag.len()..].starts_with('.'))
    }

    pub fn iter(&self) -> impl Iterator<Item = &str> {
        self.0.iter().map(String::as_str)
    }

    /// Only what these questions can see. Two sets that look the same to a scene play the same.
    pub fn seen_by(&self, asked: &BTreeSet<String>) -> Self {
        let below = |known: &str, tag: &str| known.strip_prefix(tag).is_some_and(|rest| rest.is_empty() || rest.starts_with('.'));
        Self(self.0.iter().filter(|known| asked.iter().any(|tag| below(known, tag))).cloned().collect())
    }
}

impl<T: Into<String>> FromIterator<T> for Facts {
    fn from_iter<I: IntoIterator<Item = T>>(tags: I) -> Self {
        Self(tags.into_iter().map(Into::into).collect())
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Condition {
    Knows(String),
    Not(Box<Condition>),
    All(Vec<Condition>),
    Any(Vec<Condition>),
}

impl Condition {
    /// Reads `remembers("Tag")` with `and`, `or`, `not` and brackets.
    pub fn read(text: &str) -> Result<Self, String> {
        let mut words = Words(text);
        let made = words.either()?;
        match words.peek() {
            "" => Ok(made),
            left => Err(format!("{left} does not belong in a condition")),
        }
    }

    pub fn holds(&self, facts: &Facts) -> bool {
        match self {
            Self::Knows(tag) => facts.know(tag),
            Self::Not(part) => !part.holds(facts),
            Self::All(parts) => parts.iter().all(|part| part.holds(facts)),
            Self::Any(parts) => parts.iter().any(|part| part.holds(facts)),
        }
    }

    /// Every tag it asks for.
    pub fn asks(&self, out: &mut BTreeSet<String>) {
        match self {
            Self::Knows(tag) => {
                out.insert(tag.clone());
            }
            Self::Not(part) => part.asks(out),
            Self::All(parts) | Self::Any(parts) => parts.iter().for_each(|part| part.asks(out)),
        }
    }
}

struct Words<'a>(&'a str);

impl<'a> Words<'a> {
    /// The next word, or one sign.
    fn peek(&mut self) -> &'a str {
        self.0 = self.0.trim_start();
        let word = self.0.find(|it: char| !it.is_alphanumeric()).unwrap_or(self.0.len());
        let sign = if self.0.starts_with("&&") || self.0.starts_with("||") { 2 } else { self.0.chars().next().map_or(0, char::len_utf8) };
        &self.0[..if word > 0 { word } else { sign }]
    }

    fn take(&mut self, wanted: &[&str]) -> bool {
        let next = self.peek();
        let found = wanted.contains(&next);
        if found {
            self.0 = &self.0[next.len()..];
        }
        found
    }

    fn either(&mut self) -> Result<Condition, String> {
        let mut parts = vec![self.both()?];
        while self.take(&["or", "||"]) {
            parts.push(self.both()?);
        }
        Ok(if parts.len() == 1 { parts.remove(0) } else { Condition::Any(parts) })
    }

    fn both(&mut self) -> Result<Condition, String> {
        let mut parts = vec![self.one()?];
        while self.take(&["and", "&&"]) {
            parts.push(self.one()?);
        }
        Ok(if parts.len() == 1 { parts.remove(0) } else { Condition::All(parts) })
    }

    fn one(&mut self) -> Result<Condition, String> {
        if self.take(&["not", "!"]) {
            return Ok(Condition::Not(Box::new(self.one()?)));
        }
        if self.take(&["("]) {
            let inside = self.either()?;
            return if self.take(&[")"]) { Ok(inside) } else { Err("a bracket is not closed".into()) };
        }
        let tag = self.take(&["remembers"]) && self.take(&["("]) && self.take(&["\""]);
        let Some((name, rest)) = self.0.split_once('"').filter(|_| tag) else { return Err(format!("expected remembers(\"Tag\") and found {}", self.peek())) };
        self.0 = rest;
        if self.take(&[")"]) { Ok(Condition::Knows(name.into())) } else { Err("a bracket is not closed".into()) }
    }
}
