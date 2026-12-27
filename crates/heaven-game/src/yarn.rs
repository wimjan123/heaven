//! Reads a scene file. It is the strict part of Yarn that `tools/story/text.py` describes and `the story check` explains.
//! That one gives advice, and this one only refuses what it cannot play, with the line where it stands.

use std::{collections::BTreeMap, fmt};

use crate::facts::Condition;

/// Something in the text that cannot be played.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub line: usize,
    pub text: String,
}

impl fmt::Display for Problem {
    fn fmt(&self, out: &mut fmt::Formatter) -> fmt::Result {
        write!(out, "{}: {}", self.line, self.text)
    }
}

pub(crate) fn problem<T>(line: usize, text: impl Into<String>) -> Result<T, Problem> {
    Err(Problem { line, text: text.into() })
}

/// A stretch of text that others can jump to.
#[derive(Debug)]
pub struct Part {
    pub line: usize,
    pub headers: BTreeMap<String, String>,
    pub body: Vec<Item>,
}

#[derive(Debug)]
pub enum Item {
    Line {
        speaker: String,
        text: String,
        id: String,
    },
    Choice(Vec<Answer>),
    /// The first arm whose condition holds, or else `otherwise`.
    If {
        arms: Vec<(Condition, Vec<Item>)>,
        otherwise: Vec<Item>,
    },
    Cue(String),
    Remember(String),
    Forget(String),
    Jump {
        to: String,
        line: usize,
    },
    Stop,
}

#[derive(Debug)]
pub struct Answer {
    pub text: String,
    pub id: String,
    pub silent: bool,
    pub timeout: bool,
    pub look: Option<String>,
    pub once: bool,
    pub when: Option<Condition>,
    pub body: Vec<Item>,
}

/// A line of the file without its comment: where it stands, how far it is indented, and what it says.
struct Row<'a> {
    line: usize,
    depth: usize,
    text: &'a str,
}

/// Everything before a comment, which begins with // at the start or behind a space.
fn uncommented(raw: &str) -> &str {
    let begins = |at: &usize| *at == 0 || raw[..*at].ends_with(char::is_whitespace);
    raw.match_indices("//").map(|(at, _)| at).find(begins).map_or(raw, |at| &raw[..at]).trim_end()
}

pub fn read(source: &str) -> Result<Vec<Part>, Problem> {
    let mut parts = Vec::new();
    let mut headers = BTreeMap::new();
    let mut begins = 1;
    let mut rows: Option<Vec<Row>> = None;
    for (line, raw) in source.lines().enumerate().map(|(index, raw)| (index + 1, raw)) {
        let text = uncommented(raw);
        match &mut rows {
            None if text.trim() == "---" => rows = Some(Vec::new()),
            None if text.trim().is_empty() => {}
            None => {
                let Some((key, value)) = text.split_once(':') else { return problem(line, format!("{} is no header", text.trim())) };
                if headers.is_empty() {
                    begins = line;
                }
                headers.insert(key.trim().to_owned(), value.trim().to_owned());
            }
            Some(body) if raw.trim() == "===" => {
                let body = Reader { rows: std::mem::take(body), at: 0 }.part()?;
                parts.push(Part { line: begins, headers: std::mem::take(&mut headers), body });
                rows = None;
            }
            Some(_) if raw.contains('\t') => return problem(line, "indent with spaces, not tabs"),
            // A comment is no blank line. Only a blank line splits a choice.
            Some(_) if text.trim().is_empty() && !raw.trim().is_empty() => {}
            Some(body) => body.push(Row { line, depth: text.len() - text.trim_start().len(), text: text.trim() }),
        }
    }
    match rows {
        Some(_) => problem(source.lines().count(), "the last part does not end with ==="),
        None if parts.is_empty() => problem(1, "there is no scene in this file"),
        None => Ok(parts),
    }
}

struct Reader<'a> {
    rows: Vec<Row<'a>>,
    at: usize,
}

/// What a line has behind its words.
struct Marks<'a> {
    words: &'a str,
    id: String,
    silent: bool,
    timeout: bool,
    look: Option<String>,
    once: bool,
    when: Option<Condition>,
}

fn marks(text: &str, line: usize) -> Result<Marks<'_>, Problem> {
    let tag = |at: &usize| text[..*at].ends_with(char::is_whitespace) && !text[at + 1..].starts_with(char::is_whitespace);
    let end = text.match_indices('#').map(|(at, _)| at).find(tag).unwrap_or(text.len());
    let (mut id, mut silent, mut timeout, mut look, mut once) = (None, false, false, None, false);
    for tag in text[end..].split_whitespace() {
        match tag.trim_start_matches('#') {
            "silent" => silent = true,
            "timeout" => timeout = true,
            "once" => once = true,
            other => match (other.strip_prefix("line:"), other.strip_prefix("look:")) {
                (Some(name), _) => id = Some(name.to_owned()),
                (_, Some(name)) => look = Some(name.to_owned()),
                _ => return problem(line, format!("{tag} is not known here")),
            },
        }
    }
    let mut words = text[..end].trim();
    let mut when = None;
    if let Some((before, rest)) = words.split_once("<<") {
        let test = rest.strip_prefix("if").and_then(|it| it.strip_suffix(">>"));
        let Some(test) = test else { return problem(line, "commands need a line of their own") };
        when = Some(Condition::read(test).or_else(|why| problem(line, why))?);
        words = before.trim();
    }
    let Some(id) = id else { return problem(line, "this has no #line: name yet. The command `story name` gives it one") };
    Ok(Marks { words, id, silent, timeout, look, once, when })
}

/// The name and the word of a command.
fn command<'a>(row: &Row<'a>) -> Option<(&'a str, &'a str)> {
    let inside = row.text.strip_prefix("<<")?.strip_suffix(">>")?.trim();
    let (name, word) = inside.split_once(char::is_whitespace).unwrap_or((inside, ""));
    Some((name, word.trim()))
}

impl<'a> Reader<'a> {
    fn part(mut self) -> Result<Vec<Item>, Problem> {
        let items = self.block(0)?;
        match self.rows.get(self.at) {
            Some(row) => problem(row.line, format!("{} has nothing it belongs to", row.text)),
            None => Ok(items),
        }
    }

    /// The next line with something on it.
    fn next(&mut self) -> Option<&Row<'a>> {
        while self.rows.get(self.at).is_some_and(|row| row.text.is_empty()) {
            self.at += 1;
        }
        self.rows.get(self.at)
    }

    /// Everything from here that is indented at least this far.
    fn block(&mut self, least: usize) -> Result<Vec<Item>, Problem> {
        let mut items = Vec::new();
        while let Some(row) = self.next() {
            let (line, depth, text) = (row.line, row.depth, row.text);
            if depth < least {
                break;
            }
            if text.starts_with("->") {
                items.push(Item::Choice(self.choice(depth)?));
                continue;
            }
            if !text.starts_with("<<") {
                self.at += 1;
                items.push(spoken(text, line)?);
                continue;
            }
            let Some((name, word)) = command(row) else { return problem(line, format!("{text} is no command")) };
            if matches!(name, "elseif" | "else" | "endif") {
                break;
            }
            self.at += 1;
            let word = word.to_owned();
            items.push(match name {
                "cue" => Item::Cue(word),
                "remember" => Item::Remember(word),
                "forget" => Item::Forget(word),
                "jump" => Item::Jump { to: word, line },
                "stop" => Item::Stop,
                "if" => self.branch(&word, line)?,
                _ => return problem(line, format!("<<{name}>> is no command")),
            });
        }
        Ok(items)
    }

    /// What is indented deeper than this.
    fn deeper(&mut self, depth: usize) -> Result<Vec<Item>, Problem> {
        match self.next().map(|row| row.depth) {
            Some(inner) if inner > depth => self.block(inner),
            _ => Ok(Vec::new()),
        }
    }

    fn choice(&mut self, depth: usize) -> Result<Vec<Answer>, Problem> {
        let mut answers = Vec::new();
        while let Some(row) = self.rows.get(self.at).filter(|row| row.depth == depth && row.text.starts_with("->")) {
            if !answers.is_empty() && self.rows[self.at - 1].text.is_empty() {
                return problem(row.line, "a blank line splits this choice in two");
            }
            let Marks { words, id, silent, timeout, look, once, when } = marks(&row.text[2..], row.line)?;
            let text = words.to_owned();
            self.at += 1;
            let body = self.deeper(depth)?;
            answers.push(Answer { text, id, silent, timeout, look, once, when, body });
        }
        Ok(answers)
    }

    fn branch(&mut self, test: &str, begins: usize) -> Result<Item, Problem> {
        let mut arms = Vec::new();
        let mut test = Condition::read(test).or_else(|why| problem(begins, why))?;
        loop {
            let body = self.block(0)?;
            arms.push((test, body));
            let Some(row) = self.next() else { return problem(begins, "this <<if>> has no <<endif>>") };
            let line = row.line;
            match command(row) {
                Some(("elseif", word)) => test = Condition::read(word).or_else(|why| problem(line, why))?,
                Some(("else", _)) => {
                    self.at += 1;
                    let otherwise = self.block(0)?;
                    let ends = self.next().and_then(command).is_some_and(|(name, _)| name == "endif");
                    self.at += 1;
                    return if ends { Ok(Item::If { arms, otherwise }) } else { problem(line, "only <<endif>> can follow <<else>>") };
                }
                Some(("endif", _)) => {
                    self.at += 1;
                    return Ok(Item::If { arms, otherwise: Vec::new() });
                }
                _ => return problem(begins, "this <<if>> has no <<endif>>"),
            }
            self.at += 1;
        }
    }
}

fn spoken(text: &str, line: usize) -> Result<Item, Problem> {
    let Marks { words, id, silent, timeout, look, once, when } = marks(text, line)?;
    let named = |name: &&str| name.starts_with(|it: char| it.is_ascii_uppercase()) && name.chars().all(char::is_alphanumeric);
    let Some((speaker, said)) = words.split_once(": ").filter(|(name, _)| named(name)) else {
        return problem(line, "a spoken line looks like `Keeper: Turn around.`, and a direction is a // comment");
    };
    if silent || timeout || once || look.is_some() || when.is_some() {
        return problem(line, "#silent, #timeout, #look, #once and a condition belong to answers");
    }
    Ok(Item::Line { speaker: speaker.into(), text: said.trim().into(), id })
}
