//! Text without a window: encodings, languages, matching, line commands.
//! Offsets are bytes into UTF-8 text whose lines end in `\n`; the endings of
//! the file are kept beside it ([`encoding::Decoded`]).

pub mod colours;
pub mod columns;
pub mod editorconfig;
pub mod encoding;
pub mod folding;
pub mod fuzzy;
pub mod language;
pub mod lines;
pub mod markdown;
pub mod matcher;
pub mod outline;
pub mod painted;
pub mod sameness;
pub mod syntax;
pub mod tags;
pub mod three;
pub mod words;

/// The line `offset` is in, from 0, and the byte offset that line starts at.
pub fn line_at(text: &str, offset: usize) -> (usize, usize) {
    let before = &text[..offset.min(text.len())];
    let start = before.rfind('\n').map_or(0, |at| at + 1);
    (before.matches('\n').count(), start)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_offset_is_in_one_line() {
        let text = "one\ntwo\n\nfour";
        assert_eq!(line_at(text, 0), (0, 0));
        assert_eq!(line_at(text, 5), (1, 4));
        assert_eq!(line_at(text, 8), (2, 8));
        assert_eq!(line_at(text, 99), (3, 9));
    }
}
