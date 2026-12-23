//! What does not count as a difference when files are compared (spec 18.4):
//! line endings, spaces, blank lines, case, lines by pattern. And the changes
//! of two texts under such rules, with the blocks that only moved.

use regex::RegexSet;
use serde::{Deserialize, Serialize};
use similar::{Algorithm, DiffOp, TextDiff, capture_diff_slices_deadline};
use std::borrow::Cow;
use std::ops::Range;
use std::time::{Duration, Instant};

/// A pair of texts nobody can compare in this time gets a coarser result.
const PATIENCE: Duration = Duration::from_secs(5);

/// The switches, as the settings and a comparison keep them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Leniency {
    /// CRLF, LF and CR, a byte order mark and the encoding.
    pub endings: bool,
    /// Spaces and tabs: how many, and whether there are any.
    pub spaces: bool,
    pub blank: bool,
    pub case: bool,
    /// Lines that match one of these regular expressions.
    pub patterns: bool,
}

impl Default for Leniency {
    fn default() -> Leniency {
        Leniency {
            endings: true,
            spaces: false,
            blank: false,
            case: false,
            patterns: false,
        }
    }
}

/// What the comparisons of git leave out (spec 8.3).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Overlooked {
    /// How many spaces and tabs there are.
    pub spaces: bool,
    pub blank: bool,
    /// Blocks that only moved get a color of their own.
    pub moved: bool,
}

impl Overlooked {
    pub fn is_nothing(self) -> bool {
        self == Overlooked::default()
    }

    pub fn rules(self) -> Leniency {
        Leniency {
            // How git itself treats them is settled before.
            endings: false,
            spaces: self.spaces,
            blank: self.blank,
            case: false,
            patterns: false,
        }
    }
}

/// The rules, ready to judge lines.
#[derive(Clone, Debug)]
pub struct Lenient {
    pub rules: Leniency,
    patterns: Option<RegexSet>,
}

/// A change of lines, from 0. One side may be empty: lines were only added or
/// only removed there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub old: Range<usize>,
    pub new: Range<usize>,
    /// The block these lines moved to or came from, when they only moved.
    pub moved: Option<usize>,
}

/// The patterns of the settings, one to a line or apart by `;`.
pub fn patterns(list: &str) -> Vec<&str> {
    list.split(['\n', ';'])
        .map(str::trim)
        .filter(|pattern| !pattern.is_empty())
        .collect()
}

impl Lenient {
    /// A pattern that is no regular expression is said.
    pub fn new(rules: Leniency, patterns: &[&str]) -> Result<Lenient, String> {
        let patterns = if rules.patterns && !patterns.is_empty() {
            Some(RegexSet::new(patterns).map_err(|e| e.to_string())?)
        } else {
            None
        };
        Ok(Lenient { rules, patterns })
    }

    /// Whether anything but the bytes themselves counts.
    pub fn is_lenient(&self) -> bool {
        let Leniency {
            endings,
            spaces,
            blank,
            case,
            ..
        } = self.rules;
        endings || spaces || blank || case || self.patterns.is_some()
    }

    /// What a line is compared by; `None` for a line that doesn't count.
    pub fn key<'a>(&self, line: &'a str) -> Option<Cow<'a, str>> {
        let mut key = Cow::Borrowed(line);
        if self.rules.endings {
            key = match key {
                Cow::Borrowed(line) => Cow::Borrowed(line.trim_end_matches(['\r', '\n'])),
                Cow::Owned(line) => Cow::Owned(line.trim_end_matches(['\r', '\n']).to_string()),
            };
        }
        if self.patterns.as_ref().is_some_and(|set| set.is_match(&key)) {
            return None;
        }
        if self.rules.spaces {
            key = Cow::Owned(key.split_whitespace().collect::<Vec<_>>().join(" "));
        }
        if self.rules.blank && key.trim().is_empty() {
            return None;
        }
        if self.rules.case {
            key = Cow::Owned(key.to_lowercase());
        }
        Some(key)
    }

    /// The lines of a text that count, each with its number.
    fn counted<'a>(&self, text: &'a str) -> Vec<(usize, Cow<'a, str>)> {
        lines(text)
            .enumerate()
            .filter_map(|(number, line)| Some((number, self.key(line)?)))
            .collect()
    }

    /// Whether two whole texts are alike under these rules.
    pub fn same(&self, old: &str, new: &str) -> bool {
        let (old, new) = (self.counted(old), self.counted(new));
        old.len() == new.len() && old.iter().zip(&new).all(|(a, b)| a.1 == b.1)
    }

    /// The changes from `old` to `new`, with what only moved when `moved`.
    pub fn changes(&self, old: &str, new: &str, moved: bool) -> Vec<Block> {
        let (old_lines, new_lines) = (self.counted(old), self.counted(new));
        let old_keys: Vec<&str> = old_lines.iter().map(|(_, key)| key.as_ref()).collect();
        let new_keys: Vec<&str> = new_lines.iter().map(|(_, key)| key.as_ref()).collect();
        let deadline = Some(Instant::now() + PATIENCE);
        let ops = capture_diff_slices_deadline(Algorithm::Patience, &old_keys, &new_keys, deadline);
        // Counted lines back to the lines of the texts.
        let place = |lines: &[(usize, Cow<str>)], range: Range<usize>, total: usize| {
            if range.is_empty() {
                let at = match range.start.checked_sub(1) {
                    Some(before) => lines[before].0 + 1,
                    None => 0,
                };
                return at.min(total)..at.min(total);
            }
            lines[range.start].0..lines[range.end - 1].0 + 1
        };
        let (old_total, new_total) = (lines(old).count(), lines(new).count());
        let mut blocks: Vec<Block> = Vec::new();
        for op in ops {
            if matches!(op, DiffOp::Equal { .. }) {
                continue;
            }
            let old = place(&old_lines, op.old_range(), old_total);
            let new = place(&new_lines, op.new_range(), new_total);
            match blocks.last_mut() {
                // A removal with an addition right after it is one change.
                Some(last) if last.old.end == old.start && last.new.end == new.start => {
                    last.old.end = old.end;
                    last.new.end = new.end;
                }
                _ => blocks.push(Block {
                    old,
                    new,
                    moved: None,
                }),
            }
        }
        if moved {
            self.pair_moved(&mut blocks, old, new);
        }
        blocks
    }

    /// A block that was only removed in one place and only added in another,
    /// with the same lines, moved.
    fn pair_moved(&self, blocks: &mut [Block], old: &str, new: &str) {
        let old_lines: Vec<&str> = lines(old).collect();
        let new_lines: Vec<&str> = lines(new).collect();
        let keys = |lines: &[&str], range: &Range<usize>| -> Vec<String> {
            lines[range.clone()]
                .iter()
                .filter_map(|line| self.key(line).map(Cow::into_owned))
                .collect()
        };
        for removed in 0..blocks.len() {
            let block = &blocks[removed];
            if !block.new.is_empty() || block.moved.is_some() {
                continue;
            }
            let wanted = keys(&old_lines, &block.old);
            // One line that is only a brace moves everywhere.
            let is_worth = wanted.iter().any(|line| line.trim().len() > 2);
            if !is_worth {
                continue;
            }
            let partner = (0..blocks.len()).find(|added| {
                let block = &blocks[*added];
                block.old.is_empty()
                    && block.moved.is_none()
                    && keys(&new_lines, &block.new) == wanted
            });
            if let Some(added) = partner {
                blocks[removed].moved = Some(added);
                blocks[added].moved = Some(removed);
            }
        }
    }
}

/// The line of the other side that stands beside `line` of this one, as a
/// fraction for scrolling: inside a change the sides go along at their own
/// pace, between changes line by line.
pub fn counterpart(blocks: &[Block], line: f64, from_old: bool) -> f64 {
    let (mut here, mut there) = (0.0, 0.0);
    for block in blocks {
        let (mine, theirs) = if from_old {
            (&block.old, &block.new)
        } else {
            (&block.new, &block.old)
        };
        let (start, end) = (mine.start as f64, mine.end as f64);
        if line < start {
            break;
        }
        let (other_start, other_end) = (theirs.start as f64, theirs.end as f64);
        if line < end {
            let share = (line - start) / (end - start);
            return other_start + share * (other_end - other_start);
        }
        here = end;
        there = other_end;
    }
    there + (line - here)
}

/// The lines of a text with their ends; a last line without one counts too.
pub fn lines(text: &str) -> impl Iterator<Item = &str> {
    text.split_inclusive('\n')
}

/// The parts of two lines that differ, as byte ranges of each: the words that
/// were changed inside a changed line.
pub fn words(old: &str, new: &str) -> (Vec<Range<usize>>, Vec<Range<usize>>) {
    let diff = TextDiff::configure()
        .algorithm(Algorithm::Patience)
        .timeout(PATIENCE)
        .diff_words(old, new);
    let (mut olds, mut news) = (Vec::new(), Vec::new());
    let (mut at_old, mut at_new) = (0, 0);
    for change in diff.iter_all_changes() {
        let length = change.value().len();
        match change.tag() {
            similar::ChangeTag::Equal => {
                at_old += length;
                at_new += length;
            }
            similar::ChangeTag::Delete => {
                olds.push(at_old..at_old + length);
                at_old += length;
            }
            similar::ChangeTag::Insert => {
                news.push(at_new..at_new + length);
                at_new += length;
            }
        }
    }
    (joined(olds), joined(news))
}

/// Ranges that touch become one.
fn joined(ranges: Vec<Range<usize>>) -> Vec<Range<usize>> {
    let mut out: Vec<Range<usize>> = Vec::new();
    for range in ranges {
        match out.last_mut() {
            Some(last) if last.end == range.start => last.end = range.end,
            _ => out.push(range),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lenient(rules: Leniency, patterns: &[&str]) -> Lenient {
        Lenient::new(rules, patterns).unwrap()
    }

    fn strict() -> Leniency {
        Leniency {
            endings: false,
            ..Leniency::default()
        }
    }

    #[test]
    fn each_switch_leaves_out_one_kind_of_difference() {
        let exact = lenient(strict(), &[]);
        assert!(!exact.is_lenient());
        assert!(!exact.same("a\r\nb\n", "a\nb\n"));
        assert!(lenient(Leniency::default(), &[]).same("a\r\nb\n", "a\nb\n"));
        let spaces = lenient(
            Leniency {
                spaces: true,
                ..strict()
            },
            &[],
        );
        assert!(spaces.same("let  a =\t1;\n", "let a = 1;   \n"));
        assert!(
            !spaces.same("ab\n", "a b\n"),
            "a space that was added counts"
        );
        let blank = lenient(
            Leniency {
                blank: true,
                ..Leniency::default()
            },
            &[],
        );
        assert!(blank.same("a\n\n\nb\n", "a\nb\n  \n"));
        let case = lenient(
            Leniency {
                case: true,
                ..Leniency::default()
            },
            &[],
        );
        assert!(case.same("Hello\n", "hELLO\n") && case.is_lenient());
        let rules = Leniency {
            patterns: true,
            ..Leniency::default()
        };
        let versions = lenient(rules.clone(), &patterns(r#""version": ".*";  ; "#));
        assert!(versions.same(
            "{\n\"version\": \"1.0\"\n}\n",
            "{\n\"version\": \"2.4\"\n}\n"
        ));
        assert!(Lenient::new(rules, &["(unclosed"]).is_err());
        assert!(patterns(" ; \n").is_empty());
    }

    #[test]
    fn changes_are_told_in_the_lines_of_the_texts() {
        let exact = lenient(strict(), &[]);
        let blocks = exact.changes("a\nb\nc\n", "a\nB\nc\nd\n", false);
        assert_eq!(
            blocks,
            [
                Block {
                    old: 1..2,
                    new: 1..2,
                    moved: None
                },
                Block {
                    old: 3..3,
                    new: 3..4,
                    moved: None
                }
            ]
        );
        assert!(exact.changes("same\n", "same\n", false).is_empty());
        assert_eq!(exact.changes("", "x", false)[0].new, 0..1);
        // Lines that don't count stand where they are and are not changes.
        let blank = lenient(
            Leniency {
                blank: true,
                ..Leniency::default()
            },
            &[],
        );
        let blocks = blank.changes("a\n\nb\n", "a\nb\n\nc\n", false);
        assert_eq!(blocks.len(), 1);
        assert_eq!((blocks[0].old.clone(), blocks[0].new.clone()), (3..3, 3..4));
        let removed = blank.changes("a\n\nb\n", "\n", false);
        assert_eq!(
            (removed[0].old.clone(), removed[0].new.clone()),
            (0..3, 0..0)
        );
    }

    #[test]
    fn a_block_that_only_moved_is_paired() {
        let exact = lenient(strict(), &[]);
        let old = "fn one() {}\nfn two() {}\nkeep\nlast\n";
        let new = "keep\nlast\nfn one() {}\nfn two() {}\n";
        let blocks = exact.changes(old, new, true);
        assert_eq!(blocks.len(), 2);
        assert_eq!(blocks[0].moved, Some(1));
        assert_eq!(blocks[1].moved, Some(0));
        assert!(
            exact
                .changes(old, new, false)
                .iter()
                .all(|b| b.moved.is_none())
        );
        // A brace alone is not worth calling a move.
        let braces = exact.changes("}\na\n", "a\n}\n", true);
        assert!(braces.iter().all(|block| block.moved.is_none()));
    }

    #[test]
    fn the_sides_scroll_along_each_other() {
        let blocks = [
            Block {
                old: 2..4,
                new: 2..6,
                moved: None,
            },
            Block {
                old: 10..12,
                new: 14..14,
                moved: None,
            },
        ];
        assert_eq!(counterpart(&blocks, 1.0, true), 1.0);
        assert_eq!(
            counterpart(&blocks, 3.0, true),
            4.0,
            "halfway into the change"
        );
        assert_eq!(counterpart(&blocks, 6.0, true), 8.0, "two lines more since");
        assert_eq!(
            counterpart(&blocks, 11.0, true),
            14.0,
            "lines gone on the right"
        );
        assert_eq!(counterpart(&blocks, 20.0, true), 22.0);
        assert_eq!(counterpart(&blocks, 8.0, false), 6.0);
        assert_eq!(counterpart(&[], 5.5, false), 5.5);
    }

    #[test]
    fn the_words_that_changed_inside_a_line() {
        let (old, new) = words("let tide = 4;", "let wave = 40;");
        // A word keeps the marks that stand by it.
        assert_eq!(old, [4..8, 11..13]);
        assert_eq!(new, [4..8, 11..14]);
        let (old, new) = words("same", "same");
        assert!(old.is_empty() && new.is_empty());
        assert_eq!(joined(vec![0..2, 2..4, 6..7]), [0..4, 6..7]);
    }
}
