//! Ways of the caret in a text that is not in memory (spec 4.1): by letters,
//! words, lines and paragraphs. Only what is near is read.

use super::document::Text;
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation as _;

/// No letter with all its marks is longer.
const LETTER: u64 = 128;

/// A word and the space before it end within this.
const WORD: u64 = 4 * 1024;

/// So many lines are looked through for an empty one.
const LINES: u64 = 100_000;

pub fn next_letter(text: &Text, at: u64) -> u64 {
    let part = text.read(at..text.floor(at + LETTER));
    let length = part.graphemes(true).next().map_or(0, str::len);
    at + length as u64
}

pub fn letter_before(text: &Text, at: u64) -> u64 {
    let start = text.floor(at.saturating_sub(LETTER));
    let part = text.read(start..at);
    let length = part.graphemes(true).next_back().map_or(0, str::len);
    at - length as u64
}

/// The end of the word after a place, over the space before it.
pub fn next_word(text: &Text, at: u64) -> u64 {
    let end = text.floor(at + WORD);
    let part = text.read(at..end);
    part.split_word_bound_indices()
        .find(|(_, word)| !word.trim_start().is_empty())
        .map_or(end, |(start, word)| at + (start + word.len()) as u64)
}

pub fn word_before(text: &Text, at: u64) -> u64 {
    let start = text.floor(at.saturating_sub(WORD));
    let part = text.read(start..at);
    part.split_word_bound_indices()
        .rfind(|(_, word)| !word.trim_start().is_empty())
        .map_or(start, |(word, _)| start + word as u64)
}

/// What Ctrl+Delete takes: a word, or a run of space or a line end alone.
pub fn word_to_delete(text: &Text, at: u64) -> u64 {
    let part = text.read(at..text.floor(at + WORD));
    let Some(first) = part.chars().next() else {
        return at;
    };
    if first == '\n' {
        return at + 1;
    }
    if !first.is_whitespace() {
        return next_word(text, at);
    }
    let blank = part.find(|c: char| c == '\n' || !c.is_whitespace());
    at + blank.unwrap_or(part.len()) as u64
}

/// The first letter of a line that is no space.
pub fn first_letter(text: &Text, line: &Range<u64>) -> u64 {
    let part = text.read(line.start..text.floor(line.start + WORD).min(line.end));
    let blank = part.find(|c: char| !c.is_whitespace());
    line.start + blank.unwrap_or(part.len()) as u64
}

/// The empty line after the paragraph of a place, or the one before it.
pub fn paragraph(text: &Text, at: u64, down: bool) -> u64 {
    let is_empty = |line: &Range<u64>| {
        line.end - line.start <= WORD && text.read(line.clone()).trim().is_empty()
    };
    let here = text.line_of(at);
    let mut is_inside = !is_empty(&text.line(here));
    for step in 1..LINES {
        let number = if down {
            Some(here + step)
        } else {
            here.checked_sub(step)
        };
        let Some(number) = number.filter(|number| *number < text.lines()) else {
            return if down { text.len() } else { 0 };
        };
        let line = text.line(number);
        if !is_empty(&line) {
            is_inside = true;
        } else if is_inside {
            return line.start;
        }
    }
    text.line_start(if down {
        here + LINES
    } else {
        here.saturating_sub(LINES)
    })
}

/// Some text around a range, from the beginning of a line when one is near,
/// and where it begins. Commands that look at more than a line work on it.
pub fn around(text: &Text, range: Range<u64>, reach: u64) -> (u64, String) {
    let mut start = text.floor(range.start.saturating_sub(reach));
    let end = text.floor(range.end + reach);
    if start > 0 {
        let next = text.line_start(text.line_of(start) + 1);
        if next <= range.start {
            start = next;
        }
    }
    (start, text.read(start..end))
}

/// The whole lines of a range with the one above and the one below.
pub fn with_neighbors(text: &Text, range: Range<u64>) -> Range<u64> {
    let first = text.line_of(range.start).saturating_sub(1);
    let last = text.line_of(range.end) + 1;
    text.line_start(first)..text.line(last.min(text.lines() - 1)).end
}

#[cfg(test)]
mod tests {
    use super::super::document::Document;
    use super::super::document::tests::open;
    use super::*;
    use crate::testing::Folder;

    fn document(name: &str, text: &str) -> (Folder, Document) {
        let folder = Folder::new(name);
        let original = open(&folder, text);
        (folder, Document::new(original))
    }

    #[test]
    fn letters_are_passed_with_their_marks() {
        // unslop-allow: a flag is one letter of two characters
        let flag = "\u{1F1FA}\u{1F1E6}";
        let (_folder, document) = document("huge-letters", &format!("e\u{301}{flag}\nx"));
        let text = document.text();
        let mut at = 0;
        let mut passed = Vec::new();
        while at < text.len() {
            let next = next_letter(text, at);
            assert_eq!(letter_before(text, next), at);
            passed.push(next - at);
            at = next;
        }
        assert_eq!(passed, [3, 8, 1, 1]);
        assert_eq!(
            (next_letter(text, at), letter_before(text, 0)),
            (at, 0),
            "there is nothing beyond the ends"
        );
    }

    #[test]
    fn words_are_passed_like_in_the_other_editor() {
        let words = "let  \u{447}\u{430}\u{439}ka = a.b;\n\n  end";
        let (_folder, document) = document("huge-words", words);
        let text = document.text();
        let mut at = 0;
        let mut words = Vec::new();
        while at < text.len() {
            let next = next_word(text, at);
            words.push(text.read(at..next));
            at = next;
        }
        assert_eq!(
            words,
            [
                "let",
                "  \u{447}\u{430}\u{439}ka",
                " =",
                " a.b",
                ";",
                "\n\n  end"
            ]
        );
        assert_eq!(word_before(text, text.len()), text.len() - 3);
        assert_eq!(word_before(text, 5), 0);
        let end = text.len();
        assert_eq!((next_word(text, end), word_before(text, 0)), (end, 0));
        let deleted = |at: u64| text.read(at..word_to_delete(text, at));
        assert_eq!([deleted(0), deleted(3)], ["let", "  "]);
        let end = text.line(0).end;
        assert_eq!([deleted(end), deleted(end + 2)], ["\n", "  "]);
        assert_eq!(deleted(text.len()), "");
        assert_eq!(first_letter(text, &text.line(2)), end + 4);
        assert_eq!(first_letter(text, &text.line(1)), end + 1);
    }

    #[test]
    fn paragraphs_are_parted_as_in_a_string() {
        let words = "one\ntwo\n\n\nthree\nfour\n\nfive";
        let (_folder, document) = document("huge-paragraphs", words);
        for at in 0..=words.len() {
            for down in [true, false] {
                let expected = crate::text::lines::paragraph(words, at, down) as u64;
                let found = paragraph(document.text(), at as u64, down);
                assert_eq!(found, expected, "{at}");
            }
        }
    }

    #[test]
    fn what_is_around_a_place_begins_with_a_line() {
        let (_folder, document) = document("huge-around", "one\ntwo\nthree\nfour\n");
        let text = document.text();
        assert_eq!(around(text, 9..10, 4), (8, "three\n".into()));
        assert_eq!(around(text, 9..9, 2), (8, "thr".into()));
        assert_eq!(around(text, 10..10, 1), (9, "hr".into()));
        assert_eq!(
            around(text, 0..0, 99),
            (0, "one\ntwo\nthree\nfour\n".into())
        );
        assert_eq!(text.read(with_neighbors(text, 5..6)), "one\ntwo\nthree");
        let whole = with_neighbors(text, 0..15);
        assert_eq!(text.read(whole), "one\ntwo\nthree\nfour\n");
    }
}
