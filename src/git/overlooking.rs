//! Comparisons that leave something out (spec 8.3): spaces, blank lines, and
//! blocks that only moved in a color of their own. The patch for the view shows
//! what is left out as unchanged lines, and says how many of them there are, so
//! nothing goes into a commit unseen.

use super::diff::{Change, head};
use crate::text::sameness::{Lenient, Overlooked, lines};
use std::ops::Range;

/// Two texts compared this way.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Reading {
    pub changes: Vec<Change>,
    /// For each change whether its lines only moved.
    pub moved: Vec<bool>,
    /// Lines that differ and are not among the changes.
    pub hidden: usize,
    /// Blank lines that only one side has, where they are left out.
    pub blanks: Vec<Change>,
    /// Both texts as one hunk.
    pub patch: String,
}

/// Compare `old` with `new`. A missing side is a new or a deleted file: all of
/// it counts then.
pub fn read(name: &str, old: Option<&str>, new: Option<&str>, overlook: Overlooked) -> Reading {
    let overlook = if old.is_some() && new.is_some() {
        overlook
    } else {
        Overlooked::default()
    };
    // Without patterns there is nothing that can be wrong with the rules.
    let Ok(lenient) = Lenient::new(overlook.rules(), &[]) else {
        return Reading::default();
    };
    let blocks = lenient.changes(
        old.unwrap_or_default(),
        new.unwrap_or_default(),
        overlook.moved,
    );
    let old_lines: Vec<&str> = lines(old.unwrap_or_default()).collect();
    let new_lines: Vec<&str> = lines(new.unwrap_or_default()).collect();
    let mut writer = Writer {
        lenient: &lenient,
        old: &old_lines,
        new: &new_lines,
        body: String::new(),
        hidden: 0,
        blanks: Vec::new(),
    };
    let mut at = (0, 0);
    for block in &blocks {
        writer.alike(at.0..block.old.start, at.1..block.new.start);
        writer.changed(&block.old, &block.new);
        at = (block.old.end, block.new.end);
    }
    writer.alike(at.0..old_lines.len(), at.1..new_lines.len());
    let (hidden, blanks, body) = (writer.hidden, writer.blanks, writer.body);
    let count = |lines: &[&str]| match lines.len() {
        0 => "0,0".to_string(),
        count => format!("1,{count}"),
    };
    Reading {
        patch: format!(
            "{}@@ -{} +{} @@\n{body}",
            head(name, old.is_some(), new.is_some()),
            count(&old_lines),
            count(&new_lines)
        ),
        moved: blocks.iter().map(|block| block.moved.is_some()).collect(),
        changes: blocks
            .into_iter()
            .map(|block| Change {
                old: block.old,
                new: block.new,
            })
            .collect(),
        hidden,
        blanks,
    }
}

struct Writer<'a> {
    lenient: &'a Lenient,
    old: &'a [&'a str],
    new: &'a [&'a str],
    body: String,
    hidden: usize,
    blanks: Vec<Change>,
}

impl Writer<'_> {
    /// Lines that are the same under the rules, with blank ones between them
    /// that only one side may have.
    fn alike(&mut self, old: Range<usize>, new: Range<usize>) {
        let (mut left, mut right) = (old.start, new.start);
        loop {
            let counts = |lines: &[&str], at: usize, end: usize| {
                (at < end).then(|| self.lenient.key(lines[at]).is_some())
            };
            match (
                counts(self.old, left, old.end),
                counts(self.new, right, new.end),
            ) {
                (None, None) => return,
                (Some(a), Some(b)) if a == b => {
                    let (a, b) = (self.old[left], self.new[right]);
                    self.hidden += usize::from(a != b);
                    let is_last = !a.ends_with('\n') && !b.ends_with('\n');
                    self.put(' ', b, is_last);
                    left += 1;
                    right += 1;
                }
                (Some(false), _) | (Some(true), None) => {
                    self.blank(left..left + 1, right..right);
                    self.put('-', self.old[left], !self.old[left].ends_with('\n'));
                    left += 1;
                }
                (_, Some(_)) => {
                    self.blank(left..left, right..right + 1);
                    self.put('+', self.new[right], !self.new[right].ends_with('\n'));
                    right += 1;
                }
            }
        }
    }

    fn blank(&mut self, old: Range<usize>, new: Range<usize>) {
        self.hidden += 1;
        match self.blanks.last_mut() {
            Some(last) if last.old.end == old.start && last.new.end == new.start => {
                last.old.end = old.end;
                last.new.end = new.end;
            }
            _ => self.blanks.push(Change { old, new }),
        }
    }

    fn changed(&mut self, old: &Range<usize>, new: &Range<usize>) {
        for line in &self.old[old.clone()] {
            self.put('-', line, !line.ends_with('\n'));
        }
        for line in &self.new[new.clone()] {
            self.put('+', line, !line.ends_with('\n'));
        }
    }

    fn put(&mut self, sign: char, line: &str, is_open: bool) {
        self.body.push(sign);
        self.body.push_str(line.strip_suffix('\n').unwrap_or(line));
        self.body.push('\n');
        if is_open {
            self.body.push_str("\\ No newline at end of file\n");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SPACES: Overlooked = Overlooked {
        spaces: true,
        blank: false,
        moved: false,
    };
    const BLANK: Overlooked = Overlooked {
        spaces: true,
        blank: true,
        moved: false,
    };

    fn body(reading: &Reading) -> &str {
        reading.patch.split_once("@@\n").unwrap().1
    }

    #[test]
    fn a_new_indent_hides_and_what_is_new_shows() {
        let old = "a();\nb();\nc();\n";
        let new = "if (x) {\n    a();\n    b(1);\n    c();\n}\n";
        let found = read("a.ts", Some(old), Some(new), SPACES);
        assert_eq!(
            body(&found),
            "+if (x) {\n     a();\n-b();\n+    b(1);\n     c();\n+}\n"
        );
        let ranges: Vec<_> = found
            .changes
            .iter()
            .map(|change| (change.old.clone(), change.new.clone()))
            .collect();
        assert_eq!(ranges, [(0..0, 0..1), (1..2, 2..3), (3..3, 4..5)]);
        assert_eq!((found.hidden, found.blanks.len()), (2, 0));
        assert!(found.patch.contains("@@ -1,3 +1,5 @@"));
    }

    #[test]
    fn blank_lines_stand_on_their_side_without_being_changes() {
        let old = "a\n\n\nb\nc\n";
        let new = "a\n\nb\n\n  \nC\n";
        let found = read("a.txt", Some(old), Some(new), BLANK);
        assert_eq!(body(&found), " a\n \n-\n b\n+\n+  \n-c\n+C\n");
        assert_eq!(
            found.changes,
            [Change {
                old: 4..5,
                new: 5..6
            }]
        );
        assert_eq!(found.hidden, 3);
        let sides = |change: &Change| (change.old.clone(), change.new.clone());
        let blanks: Vec<_> = found.blanks.iter().map(sides).collect();
        assert_eq!(blanks, [(2..3, 2..2), (4..4, 3..5)]);
        let only = read("a.txt", Some("a\nb\n"), Some("a\n\nb"), BLANK);
        assert!(only.changes.is_empty());
        assert_eq!((only.hidden, body(&only)), (2, " a\n+\n b\n"));
    }

    #[test]
    fn a_block_that_moved_is_told() {
        let old = "one();\ntwo();\nthree();\n";
        let new = "two();\nthree();\none();\n";
        let moved = Overlooked {
            moved: true,
            ..Overlooked::default()
        };
        let found = read("a.ts", Some(old), Some(new), moved);
        assert_eq!(found.moved, [true, true]);
        assert_eq!(found.hidden, 0);
        let plain = read("a.ts", Some(old), Some(new), Overlooked::default());
        assert_eq!(plain.moved, [false, false]);
    }

    #[test]
    fn all_of_a_new_or_a_deleted_file_counts() {
        let new = read("a.txt", None, Some("a\n\nb"), BLANK);
        assert_eq!(
            new.changes,
            [Change {
                old: 0..0,
                new: 0..3
            }]
        );
        assert!(new.patch.contains("--- /dev/null") && new.patch.contains("@@ -0,0 +1,3 @@"));
        assert!(body(&new).ends_with("+b\n\\ No newline at end of file\n"));
        let gone = read("a.txt", Some("a\n"), None, BLANK);
        assert_eq!(
            gone.changes,
            [Change {
                old: 0..1,
                new: 0..0
            }]
        );
        assert!(gone.patch.contains("@@ -1,1 +0,0 @@"));
    }

    #[test]
    fn both_sides_can_end_without_a_newline() {
        let found = read("a.txt", Some("x\n  a"), Some("y\na"), SPACES);
        assert_eq!(body(&found), "-x\n+y\n a\n\\ No newline at end of file\n");
        let one = read("a.txt", Some("x\n  a"), Some("y\na\n"), SPACES);
        assert_eq!(body(&one), "-x\n+y\n a\n");
    }
}
