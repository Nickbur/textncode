//! What typing does in a text that is not in memory (spec 4.2, 4.3 and 4.5):
//! every function says which places change and where the carets stand after
//! it.

use super::document::{Edit, Selection, Text};
use super::steps;
use crate::text::language::Language;
use crate::text::lines::{self, LineCommand};
use std::ops::Range;

/// How the file is typed into.
#[derive(Clone, Copy, Debug)]
pub struct Habits {
    /// Brackets and quotes close themselves.
    pub pairs: bool,
    /// Tab makes spaces.
    pub spaces: bool,
    pub width: usize,
}

impl Habits {
    fn unit(self) -> String {
        if self.spaces {
            " ".repeat(self.width)
        } else {
            "\t".into()
        }
    }
}

/// Places that change, and the selections then.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Outcome {
    pub edits: Vec<Edit>,
    pub after: Vec<Selection>,
}

impl Outcome {
    /// Every edit with the selection it leaves, counted from its beginning.
    fn of(parts: impl IntoIterator<Item = (Edit, Range<u64>)>) -> Outcome {
        let mut outcome = Outcome::default();
        let mut grown = 0;
        for (edit, chosen) in parts {
            let start = edit.range.start.saturating_add_signed(grown);
            grown += growth(&edit);
            outcome.after.push(Selection {
                anchor: start + chosen.start,
                head: start + chosen.end,
            });
            outcome.edits.push(edit);
        }
        outcome
    }
}

/// How much longer an edit makes the text.
fn growth(edit: &Edit) -> i64 {
    edit.text.len() as i64 - (edit.range.end - edit.range.start) as i64
}

/// The selections in their order, joined where they touch or lie over each
/// other.
pub fn in_order(mut selections: Vec<Selection>) -> Vec<Selection> {
    selections.sort_by_key(|selection| (selection.range().start, selection.range().end));
    let mut found: Vec<Selection> = Vec::with_capacity(selections.len());
    for next in selections {
        let Some(last) = found.last_mut() else {
            found.push(next);
            continue;
        };
        let (old, new) = (last.range(), next.range());
        let meets = new.start == old.end && (new.is_empty() || old.is_empty());
        if new.start >= old.end && !meets {
            found.push(next);
            continue;
        }
        let is_back = if new.is_empty() {
            last.head < last.anchor
        } else {
            next.head < next.anchor
        };
        let (start, end) = (old.start, old.end.max(new.end));
        *last = if is_back {
            Selection {
                anchor: end,
                head: start,
            }
        } else {
            Selection {
                anchor: start,
                head: end,
            }
        };
    }
    found
}

/// Put a text into every selection.
pub fn insert(selections: &[Selection], text: &str) -> Outcome {
    let length = text.len() as u64;
    Outcome::of(
        selections
            .iter()
            .map(|selection| (Edit::new(selection.range(), text), length..length)),
    )
}

/// Paste: a line for each caret when there are as many, the whole for every
/// one otherwise.
pub fn paste(selections: &[Selection], text: &str) -> Outcome {
    if selections.len() < 2 {
        return insert(selections, text);
    }
    let parts: Vec<&str> = text.trim_end_matches('\n').split('\n').collect();
    if parts.len() != selections.len() {
        return insert(selections, text);
    }
    Outcome::of(selections.iter().zip(parts).map(|(selection, part)| {
        let length = part.len() as u64;
        (Edit::new(selection.range(), part), length..length)
    }))
}

const PAIRS: [(char, char); 6] = [
    ('(', ')'),
    ('[', ']'),
    ('{', '}'),
    ('"', '"'),
    ('\'', '\''),
    ('`', '`'),
];

fn letter_at(text: &Text, at: u64) -> Option<char> {
    text.read(at..steps::next_letter(text, at)).chars().next()
}

fn letter_before(text: &Text, at: u64) -> Option<char> {
    let start = steps::letter_before(text, at);
    text.read(start..at).chars().next_back()
}

/// Letters from the keyboard.
pub fn typed(text: &Text, selections: &[Selection], letters: &str, habits: Habits) -> Outcome {
    let mut one = letters.chars();
    let (Some(letter), None, true) = (one.next(), one.next(), habits.pairs) else {
        return insert(selections, letters);
    };
    let pair = PAIRS.iter().find(|(open, _)| *open == letter);
    let closes = PAIRS.iter().any(|(_, close)| *close == letter);
    if pair.is_none() && !closes {
        return insert(selections, letters);
    }
    let width = letter.len_utf8() as u64;
    Outcome::of(selections.iter().map(|selection| {
        let range = selection.range();
        if !range.is_empty() {
            let Some((open, close)) = pair else {
                return (Edit::new(range, letters), width..width);
            };
            let inside = text.read(range.clone());
            let chosen = width..width + inside.len() as u64;
            return (Edit::new(range, format!("{open}{inside}{close}")), chosen);
        }
        let next = letter_at(text, range.start);
        if closes && next == Some(letter) {
            // Typed over the one that is there.
            return (Edit::new(range, ""), width..width);
        }
        let is_word = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_');
        let before = letter_before(text, range.start);
        let is_free = |open: char, close: char| {
            !is_word(next) && (open != close || !(is_word(before) || before == Some(open)))
        };
        match pair {
            Some((open, close)) if is_free(*open, *close) => {
                (Edit::new(range, format!("{open}{close}")), width..width)
            }
            _ => (Edit::new(range, letters), width..width),
        }
    }))
}

/// Enter: the indent of the line goes on, deeper after a bracket.
pub fn new_line(text: &Text, selections: &[Selection], habits: Habits) -> Outcome {
    Outcome::of(selections.iter().map(|selection| {
        let range = selection.range();
        let line = text.line_at(range.start);
        let indent = text.read(line.start..steps::first_letter(text, &line).min(range.start));
        let before = letter_before(text, range.start).filter(|_| range.start > line.start);
        let opens = before.is_some_and(|c| "([{".contains(c));
        let mut new = format!("\n{indent}");
        if opens || before == Some(':') {
            new.push_str(&habits.unit());
        }
        let caret = new.len() as u64;
        let closes = letter_at(text, range.end).is_some_and(|c| ")]}".contains(c));
        if opens && closes {
            new.push_str(&format!("\n{indent}"));
        }
        (Edit::new(range, new), caret..caret)
    }))
}

/// How much Backspace or Delete takes from a caret.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Reach {
    Letter,
    Word,
    /// To the beginning of the line, or to its end.
    Line,
}

pub fn delete(
    text: &Text,
    selections: &[Selection],
    forward: bool,
    reach: Reach,
    habits: Habits,
) -> Outcome {
    // What two carets take can overlap.
    let mut end = 0;
    Outcome::of(selections.iter().map(|selection| {
        let range = if selection.is_empty() {
            taken(text, selection.head, forward, reach, habits)
        } else {
            selection.range()
        };
        let range = range.start.max(end)..range.end.max(end);
        end = range.end;
        (Edit::new(range, ""), 0..0)
    }))
}

fn taken(text: &Text, at: u64, forward: bool, reach: Reach, habits: Habits) -> Range<u64> {
    match (forward, reach) {
        (true, Reach::Letter) => at..steps::next_letter(text, at),
        (true, Reach::Word) => at..steps::word_to_delete(text, at),
        (true, Reach::Line) => {
            let end = text.line_at(at).end;
            at..end.max(steps::next_letter(text, at).min(end + 1))
        }
        (false, Reach::Letter) => {
            let start = steps::letter_before(text, at);
            let around = (letter_before(text, at), letter_at(text, at));
            let is_pair = |(open, close): &(char, char)| around == (Some(*open), Some(*close));
            if habits.pairs && PAIRS.iter().any(is_pair) {
                start..steps::next_letter(text, at)
            } else {
                start..at
            }
        }
        (false, Reach::Word) => steps::word_before(text, at)..at,
        (false, Reach::Line) => {
            let start = text.line_at(at).start;
            if start == at {
                steps::letter_before(text, at)..at
            } else {
                start..at
            }
        }
    }
}

/// Tab: to the next stop, or the chosen lines one step in.
pub fn tab(text: &Text, selections: &[Selection], habits: Habits) -> Result<Outcome, &'static str> {
    let over_lines = |selection: &Selection| {
        text.line_of(selection.range().start) != text.line_of(selection.range().end)
    };
    if selections.iter().any(over_lines) {
        return indent(text, selections, false, habits);
    }
    Ok(Outcome::of(selections.iter().map(|selection| {
        let range = selection.range();
        let line = text.line_at(range.start);
        let column = text.size_before(range.start).chars - text.size_before(line.start).chars;
        let new = if habits.spaces {
            " ".repeat(habits.width - column as usize % habits.width.max(1))
        } else {
            "\t".into()
        };
        let length = new.len() as u64;
        (Edit::new(range, new), length..length)
    })))
}

/// More lines at once would hold the window up.
const MOST_LINES: u64 = 200_000;

/// Move the lines of every selection one step in or out. More lines than
/// [`MOST_LINES`] in one selection are refused, never moved in part.
pub fn indent(
    text: &Text,
    selections: &[Selection],
    out: bool,
    habits: Habits,
) -> Result<Outcome, &'static str> {
    let mut edits: Vec<Edit> = Vec::new();
    let mut next = 0;
    for selection in selections {
        let range = selection.range();
        let first = text.line_of(range.start);
        let mut last = text.line_of(range.end);
        // A selection that ends at the start of a line doesn't touch it.
        if last > first && text.line_start(last) == range.end {
            last -= 1;
        }
        if last - first > MOST_LINES {
            return Err("More than 200 000 lines are moved in or out only in a smaller file");
        }
        for number in first.max(next)..=last {
            let line = text.line(number);
            if !out {
                if !line.is_empty() {
                    edits.push(Edit::new(line.start..line.start, habits.unit()));
                }
                continue;
            }
            let end = text.floor(line.start + habits.width as u64).min(line.end);
            let head = text.read(line.start..end);
            let taken = if head.starts_with('\t') {
                1
            } else {
                head.bytes().take_while(|c| *c == b' ').count() as u64
            };
            if taken > 0 {
                edits.push(Edit::new(line.start..line.start + taken, ""));
            }
        }
        next = last + 1;
    }
    let after = selections
        .iter()
        .map(|selection| moved(*selection, &edits))
        .collect();
    Ok(Outcome { edits, after })
}

/// A selection after changes that it did not make itself.
pub fn moved(selection: Selection, edits: &[Edit]) -> Selection {
    let to = |at: u64| {
        let mut grown = 0;
        for edit in edits {
            if edit.range.start > at {
                break;
            }
            if edit.range.end > at {
                return edit.range.start.saturating_add_signed(grown);
            }
            grown += growth(edit);
        }
        at.saturating_add_signed(grown)
    };
    Selection {
        anchor: to(selection.anchor),
        head: to(selection.head),
    }
}

/// The text that is copied, and the places a cut takes: whole lines for carets
/// that chose nothing.
/// How many bytes [`copied`] would take, without reading them: without a
/// selection the whole lines of the carets, which in a large file can be the
/// whole file.
pub fn copied_size(text: &Text, selections: &[Selection]) -> u64 {
    let chosen = selections.iter().map(Selection::range);
    let chosen: u64 = chosen.map(|range| range.end - range.start).sum();
    if chosen > 0 {
        return chosen;
    }
    let mut lines: Vec<Range<u64>> = selections
        .iter()
        .map(|selection| text.line_at(selection.head))
        .collect();
    lines.dedup_by_key(|line| line.start);
    lines.iter().map(|line| line.end - line.start + 1).sum()
}

pub fn copied(text: &Text, selections: &[Selection]) -> (String, Vec<Range<u64>>) {
    let chosen: Vec<Range<u64>> = selections
        .iter()
        .map(Selection::range)
        .filter(|range| !range.is_empty())
        .collect();
    if !chosen.is_empty() {
        let parts: Vec<String> = chosen
            .iter()
            .map(|range| text.read(range.clone()))
            .collect();
        return (parts.join("\n"), chosen);
    }
    let mut ranges: Vec<Range<u64>> = Vec::new();
    let mut copy = String::new();
    for selection in selections {
        let line = text.line_at(selection.head);
        if ranges.last().is_some_and(|last| last.start == line.start) {
            continue;
        }
        copy.push_str(&text.read(line.clone()));
        copy.push('\n');
        ranges.push(line.start..text.floor(line.end + 1));
    }
    (copy, ranges)
}

/// How much text a command on lines may take into memory.
pub const COMMANDED: u64 = 64 * 1024 * 1024;

/// A command on the lines of a selection. `None` when there is nothing to do,
/// an error when the lines are too long.
pub fn on_lines(
    text: &Text,
    selection: Selection,
    command: LineCommand,
    language: &Language,
    habits: Habits,
) -> Result<Option<Outcome>, &'static str> {
    let part = steps::with_neighbors(text, selection.range());
    if part.end - part.start > COMMANDED {
        return Err("The lines are too long for this");
    }
    let near = text.read(part.clone());
    let range = selection.range();
    let chosen = (range.start - part.start) as usize..(range.end - part.start) as usize;
    let edit = lines::run(command, &near, chosen, language, habits.width);
    Ok(edit.map(|edit| {
        let place = |at: usize| part.start + at as u64;
        let range = place(edit.range.start)..place(edit.range.end);
        Outcome {
            edits: vec![Edit::new(range, edit.text)],
            after: vec![Selection {
                anchor: place(edit.selection.start),
                head: place(edit.selection.end),
            }],
        }
    }))
}

#[cfg(test)]
mod tests {
    use super::super::document::Document;
    use super::super::document::tests::{open, whole};
    use super::*;
    use crate::testing::Folder;

    const HABITS: Habits = Habits {
        pairs: true,
        spaces: true,
        width: 4,
    };

    /// A text with its carets, written as `|`, and what is chosen between `<`
    /// and `>`.
    struct Bench {
        _folder: Folder,
        document: Document,
        selections: Vec<Selection>,
    }

    impl Bench {
        fn new(name: &str, marked: &str) -> Bench {
            let folder = Folder::new(&format!("huge-typing-{name}"));
            let (mut text, mut selections, mut start) = (String::new(), Vec::new(), 0);
            for c in marked.chars() {
                let at = text.len() as u64;
                match c {
                    '|' => selections.push(Selection::caret(at)),
                    '<' => start = at,
                    '>' => selections.push(Selection {
                        anchor: start,
                        head: at,
                    }),
                    _ => text.push(c),
                }
            }
            let document = Document::new(open(&folder, &text));
            Bench {
                _folder: folder,
                document,
                selections,
            }
        }

        fn does(&mut self, act: impl Fn(&Text, &[Selection]) -> Outcome) -> String {
            let outcome = act(self.document.text(), &self.selections);
            self.document.edit(&outcome.edits, &[], &[]);
            self.selections = outcome.after;
            let mut shown = whole(&self.document);
            for selection in self.selections.iter().rev() {
                let range = selection.range();
                if range.is_empty() {
                    shown.insert(range.start as usize, '|');
                } else {
                    shown.insert(range.end as usize, '>');
                    shown.insert(range.start as usize, '<');
                }
            }
            shown
        }
    }

    #[test]
    fn brackets_and_quotes_close_themselves() {
        let letter =
            |c: &'static str| move |text: &Text, at: &[Selection]| typed(text, at, c, HABITS);
        let mut bench = Bench::new("pairs", "call|\nit|s\n");
        assert_eq!(bench.does(letter("(")), "call(|)\nit(|s\n");
        assert_eq!(bench.does(letter("x")), "call(x|)\nit(x|s\n");
        assert_eq!(bench.does(letter(")")), "call(x)|\nit(x)|s\n");
        let mut bench = Bench::new("quotes", "say <hi> |");
        assert_eq!(bench.does(letter("\"")), "say \"<hi>\" \"|\"");
        let mut bench = Bench::new("apostrophe", "don|");
        assert_eq!(bench.does(letter("'")), "don'|");
        let mut bench = Bench::new("chosen", "<one>");
        assert_eq!(bench.does(letter(")")), ")|");
        let plain = Habits {
            pairs: false,
            ..HABITS
        };
        assert_eq!(bench.does(|text, at| typed(text, at, "(", plain)), ")(|");
        assert_eq!(
            bench.does(|text, at| typed(text, at, "ab", HABITS)),
            ")(ab|"
        );
    }

    #[test]
    fn enter_keeps_the_indent() {
        let enter = |text: &Text, at: &[Selection]| new_line(text, at, HABITS);
        let mut bench = Bench::new("enter", "  fn a() {|}\n  |\nif x:|\n\tend|");
        assert_eq!(
            bench.does(enter),
            "  fn a() {\n      |\n  }\n  \n  |\nif x:\n    |\n\tend\n\t|"
        );
    }

    #[test]
    fn backspace_and_delete_take_letters_words_and_lines() {
        let press = |forward: bool, reach: Reach| {
            move |text: &Text, at: &[Selection]| delete(text, at, forward, reach, HABITS)
        };
        let mut bench = Bench::new("backspace", "one(|) two| <three>");
        assert_eq!(bench.does(press(false, Reach::Letter)), "one| tw| |");
        assert_eq!(bench.does(press(false, Reach::Word)), "| ||");
        let mut bench = Bench::new("delete", "|one two\n|three four");
        assert_eq!(
            bench.does(press(true, Reach::Letter)),
            "|ne two\n|hree four"
        );
        assert_eq!(bench.does(press(true, Reach::Word)), "| two\n| four");
        assert_eq!(bench.does(press(true, Reach::Line)), "|\n|");
        assert_eq!(bench.does(press(true, Reach::Line)), "||");
        let mut bench = Bench::new("to-start", "one\ntwo|\n|");
        assert_eq!(bench.does(press(false, Reach::Line)), "one\n||");
    }

    #[test]
    fn tab_goes_to_the_next_stop_and_moves_lines() {
        let more = |text: &Text, at: &[Selection]| tab(text, at, HABITS).unwrap();
        let less = |text: &Text, at: &[Selection]| indent(text, at, true, HABITS).unwrap();
        let mut bench = Bench::new("tab", "a|\n<b\n\nc\n>d");
        assert_eq!(bench.does(more), "    a|\n    <b\n\n    c\n>d");
        assert_eq!(bench.does(less), "a|\n<b\n\nc\n>d");
        assert_eq!(bench.does(less), "a|\n<b\n\nc\n>d");
        let mut bench = Bench::new("tab-stop", "ab|");
        assert_eq!(bench.does(more), "ab  |");
        let tabs = Habits {
            spaces: false,
            ..HABITS
        };
        assert_eq!(
            bench.does(|text, at| tab(text, at, tabs).unwrap()),
            "ab  \t|"
        );
        let mut bench = Bench::new("tab-out", "\t\tab|");
        assert_eq!(bench.does(less), "\tab|");
    }

    #[test]
    fn lines_beyond_the_limit_are_refused_and_never_moved_in_part() {
        let lines = "a\n".repeat(MOST_LINES as usize + 2);
        let bench = Bench::new("tab-many", &format!("<{lines}>"));
        let text = bench.document.text();
        let all = &bench.selections;
        assert!(tab(text, all, HABITS).is_err());
        assert!(indent(text, all, true, HABITS).is_err());
        // Within the limit nothing is refused.
        let few = [Selection { anchor: 0, head: 4 }];
        assert_eq!(indent(text, &few, false, HABITS).unwrap().edits.len(), 2);
    }

    #[test]
    fn a_line_is_pasted_for_every_caret_when_there_are_as_many() {
        let mut bench = Bench::new("paste", "|a\n|b\n");
        assert_eq!(bench.does(|_, at| paste(at, "1\n2\n")), "1|a\n2|b\n");
        assert_eq!(
            bench.does(|_, at| paste(at, "x\ny\nz")),
            "1x\ny\nz|a\n2x\ny\nz|b\n"
        );
        let text = bench.document.text();
        let (copy, ranges) = copied(text, &[Selection::caret(0), Selection::caret(1)]);
        assert_eq!((copy.as_str(), ranges.len(), ranges[0].end), ("1x\n", 1, 3));
        let carets = [Selection::caret(0), Selection::caret(1)];
        assert_eq!(copied_size(text, &carets), copy.len() as u64);
        let chosen = [Selection { anchor: 0, head: 4 }];
        assert_eq!(
            copied_size(text, &chosen),
            copied(text, &chosen).0.len() as u64
        );
        let chosen = [
            Selection { anchor: 1, head: 0 },
            Selection::caret(2),
            Selection { anchor: 3, head: 4 },
        ];
        assert_eq!(copied(text, &chosen).0, "1\ny");
    }

    #[test]
    fn selections_that_touch_become_one() {
        let of = |pairs: &[(u64, u64)]| {
            let all = pairs.iter().map(|(anchor, head)| Selection {
                anchor: *anchor,
                head: *head,
            });
            let found = in_order(all.collect());
            let pairs = found.iter().map(|one| (one.anchor, one.head));
            pairs.collect::<Vec<_>>()
        };
        assert_eq!(of(&[(9, 9), (1, 4), (3, 6)]), [(1, 6), (9, 9)]);
        assert_eq!(of(&[(4, 1), (4, 4)]), [(4, 1)]);
        assert_eq!(of(&[(1, 4), (4, 8)]), [(1, 4), (4, 8)]);
        assert_eq!(of(&[(2, 2), (2, 2)]), [(2, 2)]);
        assert_eq!(of(&[(5, 1), (8, 3)]), [(8, 1)]);
    }

    #[test]
    fn line_commands_work_on_the_lines_around() {
        let mut bench = Bench::new("lines", "one\ntwo|\nthree\nfour\n");
        let rust = crate::text::language::named("Rust").unwrap();
        let run = |command: LineCommand| {
            move |text: &Text, at: &[Selection]| {
                let outcome = on_lines(text, at[0], command, rust, HABITS);
                outcome.unwrap().unwrap_or_default()
            }
        };
        let moved = bench.does(run(LineCommand::MoveDown));
        assert_eq!(moved, "one\nthree\ntwo|\nfour\n");
        let twice = bench.does(run(LineCommand::Duplicate));
        assert_eq!(twice, "one\nthree\ntwo\ntwo|\nfour\n");
        let upper = bench.does(run(LineCommand::Upper));
        assert!(upper.contains("TWO") && upper.contains("two"), "{upper}");
    }
}
