//! Two texts that both came from a third one, put together (spec 18.5): what
//! only one side changed is taken from it, what both changed alike once, and
//! what both changed otherwise stands between git's markers, with the base.

use super::sameness::{Block, Leniency, Lenient, lines};

/// The names over the parts of a conflict.
pub struct Names<'a> {
    pub left: &'a str,
    pub base: &'a str,
    pub right: &'a str,
}

/// A part of the base that one side or both changed, with its lines on each.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Region {
    base: std::ops::Range<usize>,
    left: std::ops::Range<usize>,
    right: std::ops::Range<usize>,
    by_left: bool,
    by_right: bool,
}

/// The changes of one side against the base, exactly.
fn changes(base: &str, side: &str) -> Vec<Block> {
    let exact = Leniency {
        endings: false,
        ..Leniency::default()
    };
    Lenient::new(exact, &[])
        .map(|lenient| lenient.changes(base, side, false))
        .unwrap_or_default()
}

/// The parts of the base that changed, the changes of both sides that touch
/// each other taken together.
fn regions(left: &[Block], right: &[Block]) -> Vec<Region> {
    let mut all: Vec<(&Block, bool)> = left
        .iter()
        .map(|block| (block, true))
        .chain(right.iter().map(|block| (block, false)))
        .collect();
    all.sort_by_key(|(block, _)| (block.old.start, block.old.end));
    let mut regions: Vec<Region> = Vec::new();
    for (block, is_left) in all {
        let joins = regions.last().is_some_and(|last| {
            block.old.start < last.base.end
                || block.old.start == last.base.end
                    && (block.old.is_empty() || last.base.is_empty())
                || block.old.start == last.base.start
        });
        if joins && let Some(last) = regions.last_mut() {
            last.base.end = last.base.end.max(block.old.end);
            last.by_left |= is_left;
            last.by_right |= !is_left;
        } else {
            regions.push(Region {
                base: block.old.clone(),
                left: 0..0,
                right: 0..0,
                by_left: is_left,
                by_right: !is_left,
            });
        }
    }
    for region in &mut regions {
        region.left = place(left, &region.base);
        region.right = place(right, &region.base);
    }
    regions
}

/// The lines of a side that stand for a part of the base. Every change of
/// the side lies wholly inside the part or wholly outside it.
fn place(blocks: &[Block], base: &std::ops::Range<usize>) -> std::ops::Range<usize> {
    let grown = |block: &Block| block.new.len() as isize - block.old.len() as isize;
    let is_inside = |block: &&Block| block.old.start >= base.start && block.old.end <= base.end;
    let before: isize = blocks
        .iter()
        .filter(|block| !is_inside(block) && block.old.end <= base.start)
        .map(grown)
        .sum();
    let inside: isize = blocks.iter().filter(is_inside).map(grown).sum();
    let start = (base.start as isize + before).max(0) as usize;
    let end = (start as isize + base.len() as isize + inside).max(start as isize) as usize;
    start..end
}

fn part(text: &str, range: &std::ops::Range<usize>) -> String {
    lines(text).skip(range.start).take(range.len()).collect()
}

/// The text put together, and how many conflicts are left in it.
pub fn merged(base: &str, left: &str, right: &str, names: &Names) -> (String, usize) {
    let (by_left, by_right) = (changes(base, left), changes(base, right));
    let mut out = String::new();
    let mut at = 0;
    let mut conflicts = 0;
    for region in regions(&by_left, &by_right) {
        out.push_str(&part(base, &(at..region.base.start)));
        let (mine, theirs) = (part(left, &region.left), part(right, &region.right));
        if !region.by_right {
            out.push_str(&mine);
        } else if !region.by_left || mine == theirs {
            out.push_str(&theirs);
        } else {
            conflicts += 1;
            let ended = |text: String| {
                if text.is_empty() || text.ends_with('\n') {
                    text
                } else {
                    text + "\n"
                }
            };
            out.push_str(&format!("<<<<<<< {}\n", names.left));
            out.push_str(&ended(mine));
            out.push_str(&format!("||||||| {}\n", names.base));
            out.push_str(&ended(part(base, &region.base)));
            out.push_str("=======\n");
            out.push_str(&ended(theirs));
            out.push_str(&format!(">>>>>>> {}\n", names.right));
        }
        at = region.base.end;
    }
    out.push_str(&part(base, &(at..lines(base).count())));
    (out, conflicts)
}

#[cfg(test)]
mod tests {
    use super::*;

    const NAMES: Names = Names {
        left: "left.rs",
        base: "base.rs",
        right: "right.rs",
    };

    #[test]
    fn what_one_side_changed_is_taken_from_it() {
        let base = "a\nb\nc\nd\n";
        let left = "a\nB\nc\nd\n";
        let right = "a\nb\nc\nD\ne\n";
        assert_eq!(
            merged(base, left, right, &NAMES),
            ("a\nB\nc\nD\ne\n".into(), 0)
        );
        assert_eq!(merged(base, base, base, &NAMES), (base.into(), 0));
        // The same change on both sides is taken once.
        assert_eq!(merged(base, left, left, &NAMES), (left.into(), 0));
        // Lines only removed on one side.
        assert_eq!(merged(base, "a\nd\n", base, &NAMES), ("a\nd\n".into(), 0));
        assert_eq!(merged("", "x\n", "", &NAMES), ("x\n".into(), 0));
    }

    #[test]
    fn what_both_changed_otherwise_is_a_conflict_with_the_base() {
        let base = "a\nb\nc\n";
        let (text, conflicts) = merged(base, "a\nL\nc\n", "a\nR\nc\n", &NAMES);
        assert_eq!(conflicts, 1);
        assert_eq!(
            text,
            "a\n<<<<<<< left.rs\nL\n||||||| base.rs\nb\n=======\nR\n>>>>>>> right.rs\nc\n"
        );
        // A last line without its end still leaves the markers on their own lines.
        let (text, _) = merged("a", "l", "r", &NAMES);
        assert!(text.contains("l\n||||||| base.rs\na\n=======\nr\n>>>>>>>"));
        // Two inserts at the same place are a conflict too.
        let (_, conflicts) = merged("a\nb\n", "a\nx\nb\n", "a\ny\nb\n", &NAMES);
        assert_eq!(conflicts, 1);
    }

    #[test]
    fn a_part_of_the_base_is_found_on_a_side() {
        let blocks = changes("a\nb\nc\nd\n", "a\nX\nY\nc\nd\n");
        assert_eq!(place(&blocks, &(1..2)), 1..3);
        assert_eq!(place(&blocks, &(3..4)), 4..5);
        assert_eq!(place(&blocks, &(0..0)), 0..0);
    }
}
