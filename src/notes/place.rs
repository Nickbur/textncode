//! Where the lines of a note are now (spec 8.11). A number alone is wrong after
//! the first line that is added above, so a note remembers its lines and those
//! around them. The lines are looked for by their words; when they were
//! rewritten, their neighbors tell where they stood.

use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::ops::Range;

/// So many lines on each side tell the place.
const AROUND: usize = 3;
/// Longer lines are told apart by their beginning.
const LONG: usize = 500;
/// A longer choice of lines is told by its beginning.
const MOST: usize = 100;
/// So many lines more than there were may stand between the neighbors.
const GROWN: usize = 40;
/// Lines with fewer letters, such as a bracket, are everywhere.
const TELLING: usize = 4;

/// Lines of a text with their neighbors.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Anchor {
    /// From 0.
    pub first: usize,
    pub count: usize,
    pub lines: Vec<String>,
    before: Vec<String>,
    after: Vec<String>,
    /// The lines stood nowhere else in the text, so they are known without
    /// their neighbors as well.
    is_alone: bool,
}

/// Lines from 0.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Place {
    Same(Range<usize>),
    /// Other lines stand between the same neighbors.
    Changed(Range<usize>),
    /// Nothing is there any more; with the line that came to stand there, when
    /// the neighbors are known.
    Gone(Option<usize>),
}

impl Place {
    /// The lines a note is shown at. Lines that are gone leave an empty place.
    pub fn lines(&self) -> Option<Range<usize>> {
        match self {
            Place::Same(lines) | Place::Changed(lines) => Some(lines.clone()),
            Place::Gone(at) => at.map(|at| at..at),
        }
    }
}

fn cut(line: &str) -> &str {
    &line[..line.floor_char_boundary(LONG)]
}

/// Another indent is no other line.
fn same(kept: &str, line: &str) -> bool {
    kept.trim() == cut(line).trim()
}

/// How many neighbors are there, from the nearest one on, until one differs.
/// Empty lines are no proof. The end of the text is a neighbor as well.
fn neighbors<'a>(
    kept: impl ExactSizeIterator<Item = &'a String>,
    mut there: impl Iterator<Item = &'a str>,
) -> usize {
    let reached_the_end = kept.len() < AROUND;
    let mut found = 0;
    for line in kept {
        match there.next() {
            Some(other) if same(line, other) => found += usize::from(!line.trim().is_empty()),
            _ => return found,
        }
    }
    found + usize::from(reached_the_end && there.next().is_none())
}

impl Anchor {
    pub fn of(text: &[&str], lines: Range<usize>) -> Anchor {
        let end = lines.end.min(text.len());
        let start = lines.start.min(end);
        let keep = |range: Range<usize>| -> Vec<String> {
            text[range]
                .iter()
                .map(|line| cut(line).trim_end().to_string())
                .collect()
        };
        let mut anchor = Anchor {
            first: start,
            count: end - start,
            lines: keep(start..end.min(start + MOST)),
            before: keep(start.saturating_sub(AROUND)..start),
            after: keep(end..(end + AROUND).min(text.len())),
            is_alone: false,
        };
        let letters = anchor.lines.iter().flat_map(|line| line.chars());
        let is_telling = letters.filter(|c| c.is_alphanumeric()).count() >= TELLING;
        anchor.is_alone = is_telling && anchor.places(text).nth(1).is_none();
        anchor
    }

    /// Where the same lines stand.
    fn places(&self, text: &[&str]) -> impl Iterator<Item = usize> {
        let ends = (text.len() + 1).saturating_sub(self.lines.len());
        (0..ends).filter(|at| {
            let there = &text[*at..*at + self.lines.len()];
            let mut both = self.lines.iter().zip(there);
            both.all(|(kept, line)| same(kept, line))
        })
    }

    fn above(&self, text: &[&str], at: usize) -> usize {
        neighbors(self.before.iter().rev(), text[..at].iter().rev().copied())
    }

    fn below(&self, text: &[&str], at: usize) -> usize {
        neighbors(self.after.iter(), text[at..].iter().copied())
    }

    /// The lines as they were, with the number of neighbors that are there too.
    /// Where the same lines stand several times, the neighbors decide; when
    /// they don't either, nothing is better than a wrong place.
    fn whole(&self, text: &[&str]) -> Option<(Range<usize>, usize)> {
        if self.lines.is_empty() {
            return None;
        }
        let end = |at: usize| (at + self.count).min(text.len());
        let found: Vec<(usize, usize)> = self
            .places(text)
            .map(|at| (at, self.above(text, at) + self.below(text, end(at))))
            .collect();
        let (at, score) = *found
            .iter()
            .max_by_key(|(at, score)| (*score, Reverse(at.abs_diff(self.first))))?;
        let is_sure = score > 0 || (self.is_alone && found.len() == 1);
        is_sure.then(|| (at..end(at), score))
    }

    /// The lines between the neighbors, or beside those of one side.
    fn between(&self, text: &[&str]) -> Option<Range<usize>> {
        let starts: Vec<(usize, usize)> = (0..=text.len())
            .map(|at| (at, self.above(text, at)))
            .filter(|(_, above)| *above > 0)
            .collect();
        let pairs = starts.iter().flat_map(|(start, above)| {
            let ends = *start..=(start + self.count + GROWN).min(text.len());
            ends.map(move |end| (*start..end, *above, self.below(text, end)))
        });
        let both = pairs
            .filter(|(_, above, below)| *below > 0 && above + below > 1)
            .max_by_key(|(lines, above, below)| {
                (
                    above + below,
                    Reverse(lines.len().abs_diff(self.count)),
                    Reverse(lines.start.abs_diff(self.first)),
                )
            });
        if let Some((lines, ..)) = both {
            return Some(lines);
        }
        let above = starts
            .into_iter()
            .filter(|(_, above)| *above > 1)
            .max_by_key(|(at, above)| (*above, Reverse(at.abs_diff(self.first))));
        if let Some((start, _)) = above {
            return Some(start..(start + self.count).min(text.len()));
        }
        let end = self.first + self.count;
        let (at, _) = (0..=text.len())
            .map(|at| (at, self.below(text, at)))
            .filter(|(_, below)| *below > 1)
            .max_by_key(|(at, below)| (*below, Reverse(at.abs_diff(end))))?;
        Some(at.saturating_sub(self.count)..at)
    }
}

/// Find the lines of a note: as they were written about, or as they were seen
/// last when somebody has rewritten them since.
pub fn locate(origin: &Anchor, seen: Option<&Anchor>, text: &[&str]) -> Place {
    let first = origin.whole(text);
    let last = seen.and_then(|seen| seen.whole(text));
    match (first, last) {
        (Some((lines, score)), Some((_, later))) if score >= later => return Place::Same(lines),
        (Some((lines, _)), None) => return Place::Same(lines),
        (_, Some((lines, _))) => return Place::Changed(lines),
        (None, None) => {}
    }
    let between = seen
        .and_then(|seen| seen.between(text))
        .or_else(|| origin.between(text));
    match between {
        Some(lines) if lines.is_empty() => Place::Gone(Some(lines.start)),
        Some(lines) => Place::Changed(lines),
        None => Place::Gone(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const TEXT: &str = "use std;\n\nfn tide() {\n    let height = 1;\n    let port = 2;\n    height\n}\n\nfn far() {\n    let port = 3;\n}\n";

    fn lines(text: &str) -> Vec<&str> {
        text.lines().collect()
    }

    fn at(first: usize, text: &str) -> Place {
        let origin = Anchor::of(&lines(TEXT), first..first + 1);
        locate(&origin, None, &lines(text))
    }

    #[test]
    fn lines_move_with_what_comes_and_goes_above_them() {
        assert_eq!(at(4, TEXT), Place::Same(4..5));
        let longer = format!("// one\n// two\n{TEXT}");
        assert_eq!(at(4, &longer), Place::Same(6..7));
        // Another indent, another line ending.
        let other = TEXT.replace("    ", "\t").replace('\n', "\r\n");
        assert_eq!(at(4, &other), Place::Same(4..5));
        // Taken to another place, alone.
        assert_eq!(at(4, "a\nb\nlet port = 2;\nc\n"), Place::Same(2..3));
    }

    #[test]
    fn neighbors_tell_the_same_lines_apart() {
        assert_eq!(at(10, TEXT), Place::Same(10..11));
        assert_eq!(at(6, TEXT), Place::Same(6..7));
        // Two brackets, and nothing says which one it is.
        assert_eq!(at(6, "}\nx\n}\nx\n"), Place::Gone(None));
        // An empty line is known by what is around it.
        assert_eq!(at(7, &format!("\n\n{TEXT}")), Place::Same(9..10));
    }

    #[test]
    fn rewritten_lines_stay_between_their_neighbors() {
        let other = TEXT.replace("let port = 2;", "let quay = 5;\n    let gate = 6;");
        assert_eq!(at(4, &other), Place::Changed(4..6));
        let gone = TEXT.replace("    let port = 2;\n", "");
        assert_eq!(at(4, &gone), Place::Gone(Some(4)));
        // On one side everything is another text.
        let above = "use std;\n\nfn tide() {\n    let height = 1;\n    quay()\n";
        assert_eq!(at(4, above), Place::Changed(4..5));
        let below = "quay()\n    height\n}\n\nfn far() {\n";
        assert_eq!(at(4, below), Place::Changed(0..1));
        assert_eq!(at(4, "nothing\nof it\n"), Place::Gone(None));
        assert_eq!(at(4, ""), Place::Gone(None));
    }

    #[test]
    fn the_ends_of_a_text_are_neighbors() {
        let other = TEXT.replace("use std;", "use core;");
        assert_eq!(at(0, &other), Place::Changed(0..1));
        let alone = Anchor::of(&["one"], 0..1);
        assert_eq!(locate(&alone, None, &["two"]), Place::Changed(0..1));
        assert_eq!(locate(&alone, None, &[]), Place::Gone(Some(0)));
    }

    #[test]
    fn lines_that_were_rewritten_are_known_as_they_were_seen_last() {
        let origin = Anchor::of(&lines(TEXT), 4..5);
        let second = TEXT.replace("let port = 2;", "let port = 3;");
        let seen = Anchor::of(&lines(&second), 4..5);
        let place = |text: &str| locate(&origin, Some(&seen), &lines(text));
        // The same words stand in the other function, too.
        assert_eq!(place(&second), Place::Changed(4..5));
        assert_eq!(place(TEXT), Place::Same(4..5), "somebody took it back");
        let third = second.replace("    let port = 3;\n    height", "    height");
        assert_eq!(place(&third), Place::Gone(Some(4)));
    }

    #[test]
    fn long_lines_and_choices_are_known_by_their_beginning() {
        let long = "\u{434}".repeat(600);
        let numbers: Vec<String> = (0..300).map(|number| format!("line {number}")).collect();
        let mut text = vec![long.as_str()];
        text.extend(numbers.iter().map(String::as_str));
        let anchor = Anchor::of(&text, 0..250);
        assert_eq!((anchor.count, anchor.lines.len()), (250, MOST));
        assert!(anchor.lines[0].len() <= LONG);
        let mut later = vec!["new"];
        later.extend(&text);
        assert_eq!(locate(&anchor, None, &later), Place::Same(1..251));
    }
}
