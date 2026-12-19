//! A block of columns over several lines, as the keyboard draws it (spec 4.1).

use std::ops::Range;

/// A line and a column, both from 0. Tabs count up to their stop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Corner {
    pub row: usize,
    pub column: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Way {
    Up,
    Down,
    Left,
    Right,
}

/// From the corner it began at to the one that moves.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Block {
    pub from: Corner,
    pub to: Corner,
}

impl Block {
    pub fn rows(self) -> Range<usize> {
        self.from.row.min(self.to.row)..self.from.row.max(self.to.row) + 1
    }

    /// The block after a key. `last` is the last row of the text, `longest`
    /// the width of the longest line the block touches.
    pub fn moved(mut self, way: Way, last: usize, longest: usize) -> Block {
        let to = &mut self.to;
        match way {
            Way::Up => to.row = to.row.saturating_sub(1),
            Way::Down => to.row = (to.row + 1).min(last),
            Way::Left => to.column = to.column.min(longest).saturating_sub(1),
            Way::Right => to.column = (to.column + 1).min(longest),
        }
        self
    }

    /// The part of a line the block covers. A line that is too short has the
    /// caret at its end.
    pub fn part(self, line: &str, tab: usize) -> Range<usize> {
        let of = |corner: Corner| offset_of(line, corner.column, tab);
        let (from, to) = (of(self.from), of(self.to));
        from.min(to)..from.max(to)
    }

    /// Whether the moving corner is the left one.
    pub fn is_reversed(self) -> bool {
        self.to.column < self.from.column
    }
}

fn step(c: char, at: usize, tab: usize) -> usize {
    if c == '\t' { tab - at % tab } else { 1 }
}

pub fn width(line: &str, tab: usize) -> usize {
    line.chars().fold(0, |at, c| at + step(c, at, tab))
}

/// The byte a column begins at.
fn offset_of(line: &str, column: usize, tab: usize) -> usize {
    let mut at = 0;
    for (offset, c) in line.char_indices() {
        if at >= column {
            return offset;
        }
        at += step(c, at, tab);
    }
    line.len()
}

#[cfg(test)]
mod tests {
    use super::*;

    const START: Corner = Corner { row: 1, column: 2 };
    const BLOCK: Block = Block {
        from: START,
        to: START,
    };

    #[test]
    fn a_block_grows_to_every_side() {
        let wide = BLOCK.moved(Way::Right, 9, 4).moved(Way::Down, 9, 4);
        assert_eq!((wide.rows(), wide.to.column), (1..3, 3));
        assert_eq!(wide.part("berth", 4), 2..3);
        assert!(!wide.is_reversed());
        let back = wide.moved(Way::Left, 9, 4).moved(Way::Left, 9, 4);
        assert_eq!(back.part("berth", 4), 1..2);
        assert!(back.is_reversed());
        let up = BLOCK.moved(Way::Up, 9, 4).moved(Way::Up, 9, 4);
        assert_eq!(up.rows(), 0..2);
        let end = BLOCK.moved(Way::Right, 1, 2).moved(Way::Down, 1, 2);
        assert_eq!(end, BLOCK, "there is neither a line nor a letter more");
    }

    #[test]
    fn short_lines_tabs_and_wide_letters_are_counted() {
        let block = Block {
            from: Corner { row: 0, column: 4 },
            to: Corner { row: 0, column: 6 },
        };
        assert_eq!(block.part("\tab", 4), 1..3);
        assert_eq!(block.part("ab", 4), 2..2);
        assert_eq!(
            block.part("\u{447}\u{435}\u{440}\u{442}\u{435}\u{436}", 4),
            8..12
        );
        assert_eq!(width("\tab\t", 4), 8);
    }
}
