//! Lines as the screen shows them (spec 3.2): wrapped where they are seen, one
//! part of 16 KB at a time, so that a line of gigabytes costs no more than a
//! short one.

use super::document::Text;
use super::source::floor;
use std::collections::HashMap;
use std::ops::Range;
use std::rc::Rc;

/// A longer line is wrapped in parts of this size, each on its own: where the
/// rows of a part begin doesn't depend on those before it.
pub const PART: u64 = 16 * 1024;

/// Without wrapping a line up to this size is measured letter by letter; in a
/// longer one every letter counts as wide as the others.
const MEASURED: u64 = 20_000;

/// Parts whose rows are remembered.
const KEPT: usize = 512;

/// A row of the screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub range: Range<u64>,
    /// The line it is of, and the number of that line from 0.
    pub line: Range<u64>,
    pub number: u64,
}

impl Row {
    pub fn is_first(&self) -> bool {
        self.range.start == self.line.start
    }

    pub fn is_last(&self) -> bool {
        self.range.end == self.line.end
    }
}

/// What the rows depend on besides the text.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Shape {
    /// The width rows are wrapped at.
    pub wrap: Option<f32>,
    /// The width of a usual letter.
    pub cell: f32,
    /// Letters to a tab stop.
    pub tab: usize,
    /// The size of the font, which the measured widths belong to.
    pub font: f32,
}

/// Finds rows and remembers them.
#[derive(Default)]
pub struct Rows {
    pub shape: Shape,
    version: u64,
    /// Where the rows of a part begin. Its end is in the key as well: the last
    /// line gets longer while the file is looked through.
    parts: HashMap<(u64, u64), Rc<[u32]>>,
    widths: HashMap<char, f32>,
}

impl Rows {
    /// Forget what another text or another width gave.
    pub fn prepare(&mut self, version: u64, shape: Shape) {
        if self.shape.font != shape.font || self.shape.cell != shape.cell {
            self.widths.clear();
        }
        if self.version != version || self.shape != shape {
            self.parts.clear();
        }
        (self.version, self.shape) = (version, shape);
    }

    /// The width of a letter; `measure` is asked once for each.
    fn width(&mut self, c: char, measure: &dyn Fn(char) -> f32) -> f32 {
        if (' '..='~').contains(&c) {
            return self.shape.cell;
        }
        *self.widths.entry(c).or_insert_with(|| measure(c))
    }

    /// Where the row begins that `offset` is in.
    pub fn at(&mut self, text: &Text, offset: u64, measure: &dyn Fn(char) -> f32) -> Row {
        let number = text.line_of(offset);
        let line = text.line(number);
        self.inside(text, offset.min(line.end), line, number, measure)
    }

    fn inside(
        &mut self,
        text: &Text,
        offset: u64,
        line: Range<u64>,
        number: u64,
        measure: &dyn Fn(char) -> f32,
    ) -> Row {
        let Some(width) = self.shape.wrap else {
            return Row {
                range: line.clone(),
                line,
                number,
            };
        };
        // The end of a line belongs to its last part.
        let last = (line.end - line.start).saturating_sub(1) / PART;
        let mut index = ((offset - line.start) / PART).min(last);
        let begin = |index: u64| match index {
            0 => line.start,
            _ => text.floor(line.start + index * PART).min(line.end),
        };
        // A part can begin a little before, where its first letter does.
        if index < last && begin(index + 1) <= offset {
            index += 1;
        }
        let start = begin(index);
        let end = if index >= last {
            line.end
        } else {
            begin(index + 1)
        };
        let starts = match self.parts.get(&(start, end)) {
            Some(starts) => starts.clone(),
            None => {
                let part = text.read(start..end);
                let starts: Rc<[u32]> = self.wrap(&part, width, measure).into();
                if self.parts.len() >= KEPT {
                    self.parts.clear();
                }
                self.parts.insert((start, end), starts.clone());
                starts
            }
        };
        let inside = (offset - start) as u32;
        let row = starts.partition_point(|at| *at <= inside).saturating_sub(1);
        let from = start + u64::from(starts[row]);
        let to = starts
            .get(row + 1)
            .map_or(end, |next| start + u64::from(*next));
        Row {
            range: from..to,
            line,
            number,
        }
    }

    pub fn next(&mut self, text: &Text, row: &Row, measure: &dyn Fn(char) -> f32) -> Option<Row> {
        if !row.is_last() {
            return Some(self.inside(text, row.range.end, row.line.clone(), row.number, measure));
        }
        if row.line.end >= text.len() {
            return None;
        }
        let line = text.line(row.number + 1);
        Some(self.inside(text, line.start, line, row.number + 1, measure))
    }

    pub fn before(&mut self, text: &Text, row: &Row, measure: &dyn Fn(char) -> f32) -> Option<Row> {
        if !row.is_first() {
            let at = text.floor(row.range.start - 1);
            return Some(self.inside(text, at, row.line.clone(), row.number, measure));
        }
        let number = row.number.checked_sub(1)?;
        let line = text.line(number);
        let end = if line.is_empty() {
            line.start
        } else {
            text.floor(line.end - 1)
        };
        Some(self.inside(text, end, line, number, measure))
    }

    /// Where the rows of a part begin: at words, and inside one that is
    /// longer than a row.
    fn wrap(&mut self, part: &str, width: f32, measure: &dyn Fn(char) -> f32) -> Vec<u32> {
        let mut starts = vec![0];
        let (mut x, mut columns) = (0., 0);
        // The last place to wrap at, with what comes before it in the row.
        let mut chance: Option<(usize, f32, usize)> = None;
        let mut last = ' ';
        for (at, c) in part.char_indices() {
            let start = *starts.last().unwrap_or(&0) as usize;
            if at > start && c != ' ' && (last == ' ' || (!is_joined(c) && is_joined(last))) {
                chance = Some((at, x, columns));
            }
            let (wide, _) = self.advance(c, columns, measure);
            if x + wide > width && at > start {
                let (from, passed, skipped) = chance.take().unwrap_or((at, x, columns));
                starts.push(from as u32);
                x -= passed;
                columns -= skipped;
            }
            let (wide, next) = self.advance(c, columns, measure);
            (x, columns) = (x + wide, next);
            last = c;
        }
        starts
    }

    /// The width of a letter that stands in a column, and the column after it.
    fn advance(&mut self, c: char, column: usize, measure: &dyn Fn(char) -> f32) -> (f32, usize) {
        if c == '\t' {
            let next = after_tab(column, self.shape.tab);
            return ((next - column) as f32 * self.shape.cell, next);
        }
        (self.width(shown_as(c), measure), column + 1)
    }

    /// How far from the beginning of its row a place is.
    pub fn x_of(
        &mut self,
        text: &Text,
        row: &Row,
        offset: u64,
        measure: &dyn Fn(char) -> f32,
    ) -> f32 {
        if self.is_even(row) {
            let chars = text.size_before(offset).chars - text.size_before(row.range.start).chars;
            return chars as f32 * self.shape.cell;
        }
        let part = text.read(row.range.start..offset.min(row.range.end));
        let (mut x, mut column) = (0., 0);
        for c in part.chars() {
            let (wide, next) = self.advance(c, column, measure);
            (x, column) = (x + wide, next);
        }
        x
    }

    /// Every letter of the row counts as wide as the others.
    fn is_even(&self, row: &Row) -> bool {
        self.shape.wrap.is_none() && row.range.end - row.range.start > MEASURED
    }

    /// The place in a row that is nearest to `x`. The end of a row that goes
    /// on is the beginning of the next one, so it stays before it.
    pub fn at_x(&mut self, text: &Text, row: &Row, x: f32, measure: &dyn Fn(char) -> f32) -> u64 {
        let start = self.window(text, row, x, measure);
        let (mut now, mut column) = (start.x, start.column);
        // Wide enough for any window.
        let end = row.range.end.min(text.floor(start.at + MEASURED));
        let part = text.read(start.at..end);
        let mut last = 0;
        for (at, c) in part.char_indices() {
            let (wide, next) = self.advance(c, column, measure);
            if now + wide / 2. > x {
                return start.at + at as u64;
            }
            (now, column) = (now + wide, next);
            last = at;
        }
        if row.is_last() || part.is_empty() {
            start.at + part.len() as u64
        } else {
            start.at + last as u64
        }
    }

    /// The letter of a row that stands at `left`. Only what comes after it is
    /// drawn.
    pub fn window(
        &mut self,
        text: &Text,
        row: &Row,
        left: f32,
        measure: &dyn Fn(char) -> f32,
    ) -> Start {
        let mut start = Start {
            at: row.range.start,
            x: 0.,
            column: 0,
        };
        if left <= 0. || self.shape.wrap.is_some() {
            return start;
        }
        if self.is_even(row) {
            let column = (left / self.shape.cell).floor();
            let first = text.size_before(row.range.start).chars + column as u64;
            return Start {
                at: text.char_start(first).min(row.range.end),
                x: column * self.shape.cell,
                column: column as usize,
            };
        }
        let part = text.read(row.range.clone());
        for c in part.chars() {
            let (wide, next) = self.advance(c, start.column, measure);
            if start.x + wide > left {
                break;
            }
            start = Start {
                at: start.at + c.len_utf8() as u64,
                x: start.x + wide,
                column: next,
            };
        }
        start
    }
}

/// A letter in a row: its place, how far it is from the left, its column.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Start {
    pub at: u64,
    pub x: f32,
    pub column: usize,
}

fn after_tab(column: usize, tab: usize) -> usize {
    (column / tab.max(1) + 1) * tab.max(1)
}

/// Letters no row begins between.
fn is_joined(c: char) -> bool {
    c.is_alphanumeric() || "_-.'$%@#^~!?&=+".contains(c)
}

/// A character without a shape of its own is shown by a small sign.
fn shown_as(c: char) -> char {
    match c {
        '\0'..='\u{1F}' => char::from_u32(0x2400 + u32::from(c)).unwrap_or(c),
        '\u{7F}' => '\u{2421}',
        _ => c,
    }
}

/// A part of a line as it is drawn, with tabs as spaces, and the places of its
/// letters in the text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Shown {
    pub text: String,
    /// Pairs of places in the text and in what is drawn, where they differ.
    places: Vec<(usize, usize)>,
}

impl Shown {
    /// `column` is where the part begins in its row.
    pub fn new(part: &str, tab: usize, column: usize) -> Shown {
        if !part.contains(|c: char| c.is_control()) {
            return Shown {
                text: part.to_string(),
                places: Vec::new(),
            };
        }
        let mut shown = Shown::default();
        let mut column = column;
        for (at, c) in part.char_indices() {
            shown.places.push((at, shown.text.len()));
            if c == '\t' {
                let next = after_tab(column, tab);
                shown.text.extend(std::iter::repeat_n(' ', next - column));
                column = next;
            } else {
                shown.text.push(shown_as(c));
                column += 1;
            }
        }
        shown.places.push((part.len(), shown.text.len()));
        shown
    }

    /// The place in what is drawn of one in the text.
    pub fn drawn(&self, at: usize) -> usize {
        if self.places.is_empty() {
            return at.min(self.text.len());
        }
        let index = self.places.partition_point(|(text, _)| *text < at);
        self.places
            .get(index)
            .map_or(self.text.len(), |(_, drawn)| *drawn)
    }

    /// The place in the text of one in what is drawn.
    pub fn read(&self, at: usize) -> usize {
        if self.places.is_empty() {
            return floor(&self.text, at);
        }
        let index = self.places.partition_point(|(_, drawn)| *drawn <= at);
        self.places[index.saturating_sub(1)].0
    }
}

#[cfg(test)]
mod tests {
    use super::super::document::tests::open;
    use super::super::document::{Document, Edit};
    use super::*;
    use crate::testing::Folder;

    /// Letters of the Chinese script are twice as wide as the others.
    fn measure(c: char) -> f32 {
        if c >= '\u{4E00}' { 20. } else { 10. }
    }

    fn rows(wrap: Option<f32>) -> Rows {
        let mut rows = Rows::default();
        let shape = Shape {
            wrap,
            cell: 10.,
            tab: 4,
            font: 18.,
        };
        rows.prepare(1, shape);
        rows
    }

    /// Every row from the first to the last, and the same backwards.
    fn all(rows: &mut Rows, text: &Text) -> Vec<String> {
        let mut row = rows.at(text, 0, &measure);
        let mut found = vec![row.clone()];
        while let Some(next) = rows.next(text, &row, &measure) {
            assert_eq!(rows.at(text, next.range.start, &measure), next);
            found.push(next.clone());
            row = next;
        }
        for expected in found.iter().rev().skip(1) {
            row = rows.before(text, &row, &measure).unwrap();
            assert_eq!(row, *expected);
        }
        assert_eq!(rows.before(text, &row, &measure), None);
        found
            .iter()
            .map(|row| text.read(row.range.clone()))
            .collect()
    }

    fn document(folder: &Folder, text: &str) -> Document {
        Document::new(open(folder, text))
    }

    #[test]
    fn lines_are_wrapped_at_words() {
        let folder = Folder::new("huge-rows");
        let text = "one two three\n\nfour, five\nabcdefghijklmnop\n\u{4E00}\u{4E01}\u{4E02}\u{4E03}\u{4E04}\n";
        let document = document(&folder, text);
        let shown = all(&mut rows(Some(80.)), document.text());
        assert_eq!(
            shown,
            [
                "one two ",
                "three",
                "",
                "four, ",
                "five",
                "abcdefgh",
                "ijklmnop",
                "\u{4E00}\u{4E01}\u{4E02}\u{4E03}",
                "\u{4E04}",
                ""
            ]
        );
        let whole = all(&mut rows(None), document.text());
        assert_eq!(whole.len(), 6);
        let mut rows = rows(Some(80.));
        let last = rows.at(document.text(), u64::MAX, &measure);
        assert!(last.range.is_empty() && last.is_first() && last.is_last());
        let row = rows.at(document.text(), 8, &measure);
        assert_eq!(
            (row.number, row.is_first(), row.is_last()),
            (0, false, true)
        );
    }

    #[test]
    fn the_last_line_is_wrapped_again_when_more_of_it_is_known() {
        let folder = Folder::new("rows-grow");
        let mut rows = rows(Some(50.));
        let short = document(&folder, "one two");
        assert_eq!(all(&mut rows, short.text()), ["one ", "two"]);
        let longer = document(&folder, "one two three");
        assert_eq!(all(&mut rows, longer.text()), ["one ", "two ", "three"]);
    }

    #[test]
    fn a_line_of_any_length_is_wrapped_where_it_is_seen() {
        let folder = Folder::new("huge-long-line");
        let line = "\u{447}\u{430}\u{439}\u{43a}\u{430} 12345 ".repeat(8000);
        let mut document = document(&folder, &format!("{line}\nend"));
        let length = line.len() as u64;
        let mut all_rows = rows(Some(400.));
        let shown = all(&mut all_rows, document.text());
        assert!(shown.concat() == format!("{line}end"));
        assert!(shown.iter().all(|row| row.chars().count() <= 40));
        // A change moves only the rows of its own part and the line's end.
        let far = all_rows.at(document.text(), length / 2, &measure);
        document.edit(&[Edit::new(length - 4..length - 4, "more")], &[], &[]);
        all_rows.prepare(2, all_rows.shape);
        let again = all_rows.at(document.text(), length / 2, &measure);
        assert_eq!((again.range, again.number), (far.range, 0));
        assert_eq!(all_rows.at(document.text(), length + 6, &measure).number, 1);
    }

    #[test]
    fn places_and_distances_fit_each_other() {
        let folder = Folder::new("huge-distances");
        let long = "0123456789".repeat(5000);
        let text = format!("a\tbc\td \u{4E00}z\n{long}\n");
        let document = document(&folder, &text);
        let text = document.text();
        for wrap in [None, Some(10_000.)] {
            let mut rows = rows(wrap);
            let row = rows.at(text, 0, &measure);
            for (at, x) in [
                (0, 0.),
                (1, 10.),
                (2, 40.),
                (4, 60.),
                (5, 80.),
                (7, 100.),
                (10, 120.),
            ] {
                assert_eq!(rows.x_of(text, &row, at, &measure), x);
                assert_eq!(rows.at_x(text, &row, x + 1., &measure), at);
            }
            assert_eq!(rows.at_x(text, &row, 9999., &measure), row.range.end);
        }
        let mut rows = rows(None);
        let row = rows.at(text, 0, &measure);
        let start = rows.window(text, &row, 65., &measure);
        assert_eq!((start.at, start.x, start.column), (4, 60., 6));
        // The long line counts its letters.
        let row = rows.at(text, 100, &measure);
        let at = row.range.start + 33_333;
        assert_eq!(rows.x_of(text, &row, at, &measure), 333_330.);
        assert_eq!(rows.at_x(text, &row, 333_331., &measure), at);
        assert_eq!(rows.window(text, &row, 1e9, &measure).at, row.range.end);
        let mut wrapped = super::tests::rows(Some(100.));
        let row = wrapped.at(text, row.range.start, &measure);
        let end = wrapped.at_x(text, &row, 9999., &measure);
        assert_eq!(end, row.range.end - 1, "before the letter that is wrapped");
    }

    #[test]
    fn what_has_no_shape_is_shown_by_a_sign() {
        let shown = Shown::new("a\tb\0\u{7F}", 4, 0);
        assert_eq!(shown.text, "a   b\u{2400}\u{2421}");
        assert_eq!([0, 1, 2, 3, 5].map(|at| shown.drawn(at)), [0, 1, 4, 5, 11]);
        assert_eq!(
            [0, 1, 3, 4, 5, 8].map(|at| shown.read(at)),
            [0, 1, 1, 2, 3, 4]
        );
        assert_eq!(Shown::new("\tx", 4, 2).text, "  x");
        let plain = Shown::new("\u{447}a", 4, 0);
        assert_eq!((plain.drawn(2), plain.read(1), plain.drawn(99)), (2, 0, 3));
    }
}
