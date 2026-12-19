//! The parts of every line of a text ([`super::syntax`]), kept up to date
//! while it is edited: a change parses its own lines again and goes on only
//! as far as it makes a difference.

use super::language::Language;
use super::syntax::{Role, Span, State};
use std::ops::Range;
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};

/// A line as it was parsed, with the state after it.
#[derive(Clone)]
struct Row {
    spans: Rc<[Span]>,
    after: Rc<State>,
}

pub struct Painted {
    start: Rc<State>,
    rows: Vec<Option<Row>>,
    /// The rows before this one are right.
    right_to: usize,
    /// Rows further down that fit each other. They are right as well once the
    /// state before them is what it was.
    tail: Range<usize>,
    /// Counts the changes, for what is worked out from the rows.
    version: u64,
    /// The text has another number after every edit, and no other one has it.
    text: u64,
}

fn next_text() -> u64 {
    static TEXTS: AtomicU64 = AtomicU64::new(0);
    TEXTS.fetch_add(1, Ordering::Relaxed)
}

/// A bracket in the text: its row, its byte in the row, its colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bracket {
    pub row: usize,
    pub at: usize,
    pub depth: u8,
}

impl Painted {
    pub fn new(language: &Language, rows: usize) -> Painted {
        Painted {
            start: Rc::new(State::start(language)),
            rows: vec![None; rows.max(1)],
            right_to: 0,
            tail: 0..0,
            version: 0,
            text: next_text(),
        }
    }

    /// Rows `from..=old_to` of the text became `from..=new_to`.
    pub fn changed(&mut self, from: usize, old_to: usize, new_to: usize) {
        self.version += 1;
        self.text = next_text();
        let count = self.rows.len();
        let from = from.min(count - 1);
        let old_end = (old_to + 1).clamp(from + 1, count);
        let new_end = new_to.max(from) + 1;
        // What fits together below the change, with the rows moved along.
        let below = if self.right_to >= old_end {
            old_end..self.right_to
        } else if self.tail.end > old_end {
            self.tail.start.max(old_end)..self.tail.end
        } else {
            0..0
        };
        let first = self.rows[from].clone();
        // The old parts stay until the new ones are there, so nothing
        // flickers.
        self.rows.splice(
            from..old_end,
            std::iter::repeat_with(|| first.clone()).take(new_end - from),
        );
        let moved = |row: usize| row + new_end - old_end;
        self.tail = if below.is_empty() {
            0..0
        } else {
            moved(below.start)..moved(below.end)
        };
        self.right_to = self.right_to.min(from);
    }

    /// The first row that has to be parsed, with the state before it.
    pub fn next(&self) -> Option<(usize, Rc<State>)> {
        if self.start.is_plain() {
            return None;
        }
        (self.right_to < self.rows.len()).then(|| (self.right_to, self.before(self.right_to)))
    }

    fn before(&self, row: usize) -> Rc<State> {
        row.checked_sub(1)
            .and_then(|above| self.rows[above].as_ref())
            .map_or_else(|| self.start.clone(), |row| row.after.clone())
    }

    /// Take the next row. Returns whether there is more to parse.
    pub fn take(&mut self, spans: Vec<Span>, after: State) -> bool {
        self.version += 1;
        let row = self.right_to;
        let before = self.before(row);
        // Most lines leave the state as it was: those share one copy.
        let after = if *before == after {
            before
        } else {
            Rc::new(after)
        };
        // The state above the tail is what it was: the tail is right, too.
        let known = self.rows[row].as_ref().map(|row| row.after.clone());
        let meets = row + 1 == self.tail.start && known.is_some_and(|known| *known == *after);
        self.rows[row] = Some(Row {
            spans: spans.into(),
            after,
        });
        self.right_to = row + 1;
        if meets {
            self.right_to = self.tail.end;
            self.tail = 0..0;
        } else if self.right_to > self.tail.start {
            // The difference goes on into the tail, which gets shorter.
            self.tail.start = self.right_to.min(self.tail.end);
        }
        self.right_to < self.rows.len()
    }

    pub fn spans(&self, row: usize) -> &[Span] {
        self.rows
            .get(row)
            .and_then(Option::as_ref)
            .map_or(&[], |row| &row.spans)
    }

    pub fn rows(&self) -> usize {
        self.rows.len()
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    /// For what depends on the text alone, however much of it is parsed.
    pub fn text_version(&self) -> u64 {
        self.text
    }

    /// The brackets of a row in their order; those in strings and comments are
    /// none.
    fn brackets(&self, row: usize, line: &str) -> Vec<(Bracket, char)> {
        let mut found = Vec::new();
        let mut from = 0;
        for span in self.spans(row) {
            let to = span.to.min(line.len());
            if let Role::Bracket(depth) = span.role
                && let Some(text) = line.get(from..to)
            {
                let place = |(offset, c)| {
                    let at = from + offset;
                    (Bracket { row, at, depth }, c)
                };
                found.extend(text.char_indices().map(place));
            }
            from = to;
        }
        found
    }

    /// The innermost pair of brackets around a place, looked for in `reach`
    /// rows each way. `line` gives the text of a row.
    pub fn pair_around(
        &self,
        line: impl Fn(usize) -> String,
        row: usize,
        at: usize,
        reach: usize,
    ) -> Option<(Bracket, Bracket)> {
        let opens = |c: char| "([{".contains(c);
        let mut depth = 0usize;
        let first = row.saturating_sub(reach);
        let open = (first..=row).rev().find_map(|above| {
            let brackets = self.brackets(above, &line(above));
            let before = |bracket: &Bracket| above < row || bracket.at < at;
            brackets
                .into_iter()
                .rev()
                .filter(|(bracket, _)| before(bracket))
                .find_map(|(bracket, c)| match (opens(c), depth) {
                    (true, 0) => Some(bracket),
                    (true, _) => {
                        depth -= 1;
                        None
                    }
                    (false, _) => {
                        depth += 1;
                        None
                    }
                })
        })?;
        depth = 0;
        let last = (row + reach).min(self.rows.len().saturating_sub(1));
        let close = (row..=last).find_map(|below| {
            let brackets = self.brackets(below, &line(below));
            let after = |bracket: &Bracket| below > row || bracket.at >= at;
            brackets
                .into_iter()
                .filter(|(bracket, _)| after(bracket))
                .find_map(|(bracket, c)| match (opens(c), depth) {
                    (false, 0) => Some(bracket),
                    (false, _) => {
                        depth -= 1;
                        None
                    }
                    (true, _) => {
                        depth += 1;
                        None
                    }
                })
        })?;
        Some((open, close))
    }
}

/// The width of the space a line begins with, a tab up to the next fourth
/// column.
pub fn indent(line: &str) -> usize {
    let mut width = 0;
    for c in line.chars() {
        match c {
            ' ' => width += 1,
            '\t' => width += 4 - width % 4,
            _ => break,
        }
    }
    width
}

/// The innermost level of indentation around a row: the column of its guide
/// and the rows it runs along. `line` gives the text of a row, `width` is one
/// step.
pub fn level(
    line: impl Fn(usize) -> String,
    rows: usize,
    row: usize,
    width: usize,
    reach: usize,
) -> Option<(usize, std::ops::Range<usize>)> {
    // An empty line belongs to what is around it.
    let depth = |row: usize| {
        let line = line(row);
        (!line.trim().is_empty()).then(|| indent(&line))
    };
    let here = depth(row)?;
    // The line that opens a block belongs to the block.
    let below = (row + 1..rows.min(row + 1 + reach)).find_map(depth);
    let own = if below.is_some_and(|below| below > here) {
        here + 1
    } else {
        here
    };
    let column = own.checked_sub(1)? / width.max(1) * width.max(1);
    let inside = |row: &usize| depth(*row).is_none_or(|depth| depth > column);
    let first = (row.saturating_sub(reach)..row)
        .rev()
        .take_while(inside)
        .last()
        .unwrap_or(row);
    let first = if here > column { first } else { row + 1 };
    let mut last = (row + 1..rows.min(row + reach))
        .take_while(inside)
        .last()
        .unwrap_or(row);
    while last > first && depth(last).is_none() {
        last -= 1;
    }
    (first <= last).then_some((column, first..last + 1))
}

#[cfg(test)]
mod tests {
    use super::super::language::named;
    use super::super::syntax::Role;
    use super::*;

    /// Parse what has to be parsed; returns how many rows that were.
    fn paint(painted: &mut Painted, text: &str) -> usize {
        let lines: Vec<&str> = text.split_inclusive('\n').collect();
        let mut count = 0;
        while let Some((row, before)) = painted.next() {
            let mut state = (*before).clone();
            let spans = state.line(lines.get(row).copied().unwrap_or_default());
            painted.take(spans, state);
            count += 1;
        }
        count
    }

    fn fresh(text: &str) -> Painted {
        let mut painted = Painted::new(named("Rust").unwrap(), text.matches('\n').count() + 1);
        paint(&mut painted, text);
        painted
    }

    fn roles(painted: &Painted) -> Vec<Vec<Role>> {
        (0..painted.rows.len())
            .map(|row| painted.spans(row).iter().map(|span| span.role).collect())
            .collect()
    }

    #[test]
    fn a_change_parses_its_own_line_again() {
        let text = "fn a() {\n    one();\n}\nfn b() {}\n";
        let mut painted = fresh(text);
        painted.changed(1, 1, 1);
        assert!(painted.next().is_some());
        let new = "fn a() {\n    two(1);\n}\nfn b() {}\n";
        assert_eq!(paint(&mut painted, new), 1);
        assert_eq!(roles(&painted), roles(&fresh(new)));
    }

    #[test]
    fn a_comment_that_opens_reaches_the_rest_of_the_file() {
        let mut painted = fresh("a();\nb();\nc();\n");
        painted.changed(0, 0, 0);
        let new = "/* a();\nb();\nc();\n";
        assert_eq!(paint(&mut painted, new), 4);
        assert_eq!(painted.spans(2)[0].role, Role::Comment);
        painted.changed(0, 0, 0);
        assert_eq!(paint(&mut painted, "a();\nb();\nc();\n"), 4);
        assert_eq!(roles(&painted), roles(&fresh("a();\nb();\nc();\n")));
    }

    #[test]
    fn rows_that_come_and_go_move_the_rest_along() {
        let mut painted = fresh("a();\nb();\nc();\nd();\n");
        painted.changed(1, 1, 3);
        let longer = "a();\nb();\nlet x = 1;\n\"s\";\nc();\nd();\n";
        assert_eq!(paint(&mut painted, longer), 3);
        assert_eq!(roles(&painted), roles(&fresh(longer)));
        painted.changed(0, 4, 0);
        let shorter = "a();\nd();\n";
        assert_eq!(paint(&mut painted, shorter), 1);
        assert_eq!(roles(&painted), roles(&fresh(shorter)));
    }

    #[test]
    fn changes_one_after_the_other_need_no_parsing_between() {
        let text = "a();\nb();\nc();\nd();\ne();\nf();\n";
        let mut painted = fresh(text);
        painted.changed(4, 4, 4);
        painted.changed(1, 1, 1);
        let new = "a();\n\"b\";\nc();\nd();\n/* e();\nf();\n";
        paint(&mut painted, new);
        assert_eq!(roles(&painted), roles(&fresh(new)));
        assert!(painted.next().is_none());
        assert_eq!(painted.rows(), 7);
    }

    #[test]
    fn a_text_is_painted_bit_by_bit() {
        let text = "a();\n/* b();\nc(); */\n";
        let mut painted = Painted::new(named("Rust").unwrap(), 4);
        assert!(painted.spans(0).is_empty() && painted.spans(99).is_empty());
        let (row, before) = painted.next().unwrap();
        let mut state = (*before).clone();
        let spans = state.line("a();\n");
        assert!(painted.take(spans, state));
        assert_eq!(row, 0);
        // An edit above what is parsed so far.
        painted.changed(0, 0, 0);
        paint(&mut painted, text);
        assert_eq!(roles(&painted), roles(&fresh(text)));
    }

    #[test]
    fn the_pair_around_a_place_is_the_innermost() {
        let text = "fn a() {\n    b(\")\", [1]);\n    // }\n}\n";
        let painted = fresh(text);
        let lines: Vec<String> = text.split_inclusive('\n').map(String::from).collect();
        let line = |row: usize| lines.get(row).cloned().unwrap_or_default();
        let pair = |row, at| {
            let found = painted.pair_around(line, row, at, 100);
            found.map(|(open, close)| ((open.row, open.at), (close.row, close.at)))
        };
        assert_eq!(pair(1, 0), Some(((0, 7), (3, 0))));
        assert_eq!(pair(2, 5), Some(((0, 7), (3, 0))));
        assert_eq!(pair(1, 8), Some(((1, 5), (1, 14))));
        assert_eq!(pair(1, 12), Some(((1, 11), (1, 13))));
        assert_eq!(pair(0, 2), None);
        assert!(painted.pair_around(line, 2, 0, 1).is_none());
        assert!(painted.version() > 0);
    }

    #[test]
    fn the_indentation_around_a_row_has_a_column_and_rows() {
        let text = "def a():\n    if b:\n        c()\n\n        d()\n    e()\n\nf()\n";
        let rows: Vec<&str> = text.split('\n').collect();
        let of = |row: usize| level(|row| rows[row].to_string(), rows.len(), row, 4, 100);
        assert_eq!(of(2), Some((4, 2..5)));
        // The line above a block opens it.
        assert_eq!(of(1), Some((4, 2..5)));
        assert_eq!(of(0), Some((0, 1..6)));
        assert_eq!(of(5), Some((0, 1..6)));
        assert_eq!(of(3), None);
        assert_eq!(of(7), None);
    }

    #[test]
    fn a_text_has_another_number_after_every_edit_but_not_while_it_is_parsed() {
        let rust = named("Rust").unwrap();
        let mut painted = Painted::new(rust, 3);
        let number = painted.text_version();
        assert_ne!(Painted::new(rust, 3).text_version(), number);
        let (_, before) = painted.next().unwrap();
        let mut state = (*before).clone();
        let spans = state.line("fn a() {}\n");
        painted.take(spans, state);
        assert_eq!(painted.text_version(), number);
        painted.changed(1, 1, 1);
        assert_ne!(painted.text_version(), number);
        assert_eq!((indent("  a"), indent(" \tb")), (2, 4));
    }

    #[test]
    fn a_text_without_a_grammar_is_done_at_once() {
        assert!(Painted::new(named("Log").unwrap(), 5).next().is_none());
        assert!(Painted::new(named("Rust").unwrap(), 5).next().is_some());
    }
}
