//! A long line as subtitles: in pieces that somebody can read, each when it is spoken. Letters never get smaller for a long line.

/// Characters in a row, and rows at the same time.
const ROW: usize = 42;
const ROWS: usize = 2;
/// Seconds that a piece stays at least.
const LEAST: f64 = 1.2;
/// Words with a full stop that end no sentence.
const SHORT: [&str; 6] = ["Dr.", "Mr.", "Mrs.", "Ms.", "St.", "No."];

/// Part of a line, and the second after the beginning of the voice at which it comes.
#[derive(Clone, Debug, PartialEq)]
pub struct Piece {
    pub at: f64,
    pub text: String,
}

fn fits(text: &str) -> bool {
    crate::screen::wrap(text, ROW as f32, |it| it.chars().count() as f32).len() <= ROWS
}

/// What it costs to go on in another piece after this word.
fn ends(word: &str) -> f64 {
    let bare = word.trim_end_matches(['"', '\'', '”', '’', ')']);
    match bare.chars().last() {
        Some('.' | '?' | '!' | '…') if !SHORT.contains(&bare) => 0.0,
        Some(',' | ';' | ':' | '–' | '—') => 0.35,
        _ => 4.0,
    }
}

/// Cuts a line at the end of a sentence, or else at a comma, and only within one when nothing else fits. `starts` has the second at which each
/// word begins. Without it the length of the words tells that, over the `seconds` of the voice.
pub fn cut(text: &str, starts: Option<&[f32]>, seconds: f64) -> Vec<Piece> {
    let text = text.trim();
    let words: Vec<&str> = text.split_whitespace().collect();
    if words.is_empty() || fits(text) {
        return vec![Piece { at: 0.0, text: text.into() }];
    }
    let sizes: Vec<usize> = words.iter().map(|it| it.chars().count() + 1).collect();
    let whole = sizes.iter().sum::<usize>() as f64;
    let begins = |index: usize| match starts.filter(|it| it.len() == words.len()) {
        _ if index == 0 => 0.0,
        _ if index == words.len() => seconds,
        Some(starts) => f64::from(starts[index]),
        None => seconds * sizes[..index].iter().sum::<usize>() as f64 / whole,
    };
    // The cheapest way to each word, and where its last piece begins.
    let mut best = vec![(f64::INFINITY, 0); words.len() + 1];
    best[0].0 = 0.0;
    for until in 1..=words.len() {
        for from in (0..until).rev() {
            let piece = words[from..until].join(" ");
            if !fits(&piece) && until - from > 1 {
                break;
            }
            let short = (LEAST - (begins(until) - begins(from))).max(0.0) * 8.0;
            // Pieces of about the same length are easier to follow than a full one and a stump.
            let size = piece.chars().count() as f64 / (ROW * ROWS) as f64;
            let last = if until == words.len() { 0.0 } else { ends(words[until - 1]) };
            let cost = best[from].0 + last + short + 0.6 + (1.0 - size).powi(2);
            if cost < best[until].0 {
                best[until] = (cost, from);
            }
        }
    }
    let mut out = Vec::new();
    let mut until = words.len();
    while until > 0 {
        let from = best[until].1;
        out.push(Piece { at: begins(from), text: words[from..until].join(" ") });
        until = from;
    }
    out.reverse();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const LONG: &str = "So, let's see. We are here, in the warm and safe house. Ah, yes, here. This is the well I was telling you about. Eight kilometers out. \
                        Usually takes twenty minutes by cart. If the roads aren't frozen and the wind isn't trying to kill you. Every bucket buys us five hours.";

    #[test]
    fn a_short_line_stays_whole() {
        assert_eq!(cut("Thank you, Anna.", None, 1.0), [Piece { at: 0.0, text: "Thank you, Anna.".into() }]);
    }

    #[test]
    fn a_long_line_is_cut_at_sentences_and_nothing_is_lost() {
        let pieces = cut(LONG, None, 21.8);
        assert!(pieces.len() >= 4, "{pieces:#?}");
        assert!(pieces.iter().all(|it| fits(&it.text) && it.text.ends_with('.')), "{pieces:#?}");
        assert_eq!(pieces.iter().map(|it| it.text.as_str()).collect::<Vec<_>>().join(" "), LONG);
        let ends = pieces.iter().skip(1).map(|it| it.at).chain([21.8]);
        assert!(pieces.iter().zip(ends).all(|(it, until)| until - it.at >= LEAST), "{pieces:#?}");
    }

    #[test]
    fn each_piece_comes_with_its_first_word() {
        let count = LONG.split_whitespace().count();
        let starts: Vec<f32> = (0..count).map(|it| it as f32 * 0.4 + 0.1).collect();
        for piece in cut(LONG, Some(&starts), count as f64 * 0.4) {
            let before = LONG[..LONG.find(&piece.text).unwrap()].split_whitespace().count();
            assert!(before == 0 && piece.at == 0.0 || (piece.at - f64::from(starts[before])).abs() < 1e-6, "{piece:?}");
        }
        // Times of another text say nothing about this one.
        assert_eq!(cut(LONG, Some(&starts[1..]), 21.8), cut(LONG, None, 21.8));
    }

    #[test]
    fn a_sentence_without_an_end_is_cut_at_a_comma_or_between_words() {
        let text =
            "I walked all the way down to the lower gate in the dark, and there was nobody at the counter who could tell me where the last cart had gone";
        let pieces = cut(text, None, 9.0);
        assert!(pieces.len() == 2 && pieces[0].text.ends_with("dark,"), "{pieces:#?}");
        let endless = "one two three four five six seven eight nine ten ".repeat(6);
        assert!(cut(&endless, None, 30.0).iter().all(|it| fits(&it.text)));
        assert!(ends("Dr.") > 1.0 && ends("frozen.\"") == 0.0);
    }
}
