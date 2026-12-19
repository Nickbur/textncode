//! What differs between two texts that are not in memory (spec 8.3). Both are
//! read side by side; where they part, the place is looked for from which they
//! are the same again.

use super::document::Text;
use crate::git::diff::{self, Change};
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hasher as _};
use std::io::Result;
use std::ops::Range;

/// So much of both texts is compared at once.
const STEP: u64 = 1024 * 1024;

/// How far the texts are read to find the same lines again, the next time
/// four times as far.
const NEAR: u64 = 256 * 1024;
const FAR: u64 = 64 * 1024 * 1024;

/// So many lines in a row have to be the same.
const ALIKE: usize = 3;

/// A part with differences up to this size is compared line by line.
const FINE: u64 = 4 * 1024 * 1024;

/// More than this nobody reads through, and the view holds all of it.
const SHOWN: usize = 4 * 1024 * 1024;

/// What is shown of one line.
const LINE: u64 = 4 * 1024;

pub struct Compared {
    pub changes: Vec<Change>,
    /// The changes with a few lines around each, as git writes them.
    pub patch: String,
    /// There are more differences than these.
    pub is_cut: bool,
}

/// One of the texts with the line it is compared at.
struct Place<'a> {
    text: Option<&'a Text>,
    at: u64,
    line: usize,
}

impl Place<'_> {
    fn end(&self) -> u64 {
        self.text.map_or(0, Text::len)
    }

    fn load(&self, range: Range<u64>) -> Result<String> {
        match self.text {
            Some(text) => text.load(text.floor(range.start)..text.floor(range.end)),
            None => Ok(String::new()),
        }
    }

    fn pass(&mut self, bytes: u64, lines: usize) {
        self.at += bytes;
        self.line += lines;
    }

    /// The lines in the next `length` bytes: what each is told by, and how long
    /// it is. After the last line of the text come some that only the end of
    /// the other text has, too.
    fn lines(&self, length: u64) -> Result<(Vec<(u64, u64)>, bool)> {
        let is_end = self.at + length >= self.end();
        let part = self.load(self.at..self.at + length)?;
        let mut lines: Vec<(u64, u64)> = part
            .split_inclusive('\n')
            .filter(|line| is_end || line.ends_with('\n'))
            .map(|line| {
                let mut hasher = DefaultHasher::new();
                hasher.write(line.as_bytes());
                (hasher.finish(), line.len() as u64)
            })
            .collect();
        if is_end {
            lines.extend([(0, 0); ALIKE]);
        }
        Ok((lines, is_end))
    }
}

/// Compare two texts; a missing one is a file that is not there. `told` hears
/// how much of the new text is done and says whether to go on.
pub fn compare(
    name: &str,
    old: Option<&Text>,
    new: Option<&Text>,
    context: usize,
    mut told: impl FnMut(u64) -> bool,
) -> Result<Option<Compared>> {
    let place = |text| Place {
        text,
        at: 0,
        line: 0,
    };
    let (mut left, mut right) = (place(old), place(new));
    let mut patch = Patch::new(name, old, new, context);
    let mut is_cut = false;
    while skip_same(&mut left, &mut right, &mut told)? {
        if !told(right.at) {
            return Ok(None);
        }
        let parts = part_until_same(&left, &right)?;
        is_cut = parts.is_none();
        let (gone, came) = parts.unwrap_or_else(|| {
            let rest = |place: &Place| {
                let lines = place.text.map_or(0, |text| text.lines() as usize);
                (place.end() - place.at, lines.saturating_sub(place.line))
            };
            (rest(&left), rest(&right))
        });
        for change in fine(&left, &right, gone, came)? {
            is_cut |= !patch.add(change);
        }
        left.pass(gone.0, gone.1);
        right.pass(came.0, came.1);
        if is_cut {
            break;
        }
    }
    Ok(told(right.at).then(|| patch.done(is_cut)))
}

/// Go on to the first line that differs; `false` when there is none.
fn skip_same(
    left: &mut Place,
    right: &mut Place,
    told: &mut impl FnMut(u64) -> bool,
) -> Result<bool> {
    // How much is the same behind the last line end.
    let mut seen = 0;
    loop {
        let next = |place: &Place| {
            let from = place.at + seen;
            place.load(from..(from + STEP).min(place.end()))
        };
        let (a, b) = (next(left)?, next(right)?);
        let (a, b) = (a.as_bytes(), b.as_bytes());
        let same = a.iter().zip(b).take_while(|(a, b)| a == b).count();
        if let Some(end) = memchr::memrchr(b'\n', &a[..same]) {
            let lines = memchr::memchr_iter(b'\n', &a[..=end]).count();
            let passed = seen + end as u64 + 1;
            left.pass(passed, lines);
            right.pass(passed, lines);
            seen = (same - end - 1) as u64;
        } else {
            seen += same as u64;
        }
        if same < a.len() || same < b.len() || same == 0 || !told(right.at) {
            let is_at_end = |place: &Place| place.at + seen >= place.end();
            return Ok(!(is_at_end(left) && is_at_end(right)));
        }
    }
}

type Part = (u64, usize);

/// The parts of both texts that differ, up to the next lines they share, in
/// bytes and lines. `None` when there are no such lines near enough.
fn part_until_same(left: &Place, right: &Place) -> Result<Option<(Part, Part)>> {
    let mut length = NEAR;
    while length <= FAR {
        let (a, a_ends) = left.lines(length)?;
        let (b, b_ends) = right.lines(length)?;
        if let Some((gone, came)) = nearest(&a, &b) {
            let size = |lines: &[(u64, u64)], count: usize| {
                let bytes = lines[..count].iter().map(|line| line.1).sum();
                (bytes, count)
            };
            return Ok(Some((size(&a, gone), size(&b, came))));
        }
        if a_ends && b_ends {
            break;
        }
        length *= 4;
    }
    Ok(None)
}

/// The first lines that are the same on both sides, as near as possible.
fn nearest(a: &[(u64, u64)], b: &[(u64, u64)]) -> Option<(usize, usize)> {
    let mut known = HashMap::new();
    for (at, lines) in a.windows(ALIKE).enumerate() {
        known.entry(lines).or_insert(at);
    }
    let mut best: Option<(usize, usize)> = None;
    for (came, lines) in b.windows(ALIKE).enumerate() {
        if best.is_some_and(|(gone, before)| came >= gone + before) {
            break;
        }
        if let Some(gone) = known.get(lines)
            && best.is_none_or(|(a, b)| gone + came < a + b)
        {
            best = Some((*gone, came));
        }
    }
    best
}

/// The changes inside two parts that differ, with the lines counted from the
/// beginning of the texts.
fn fine(left: &Place, right: &Place, gone: Part, came: Part) -> Result<Vec<Change>> {
    if gone.0.max(came.0) > FINE {
        return Ok(vec![Change {
            old: left.line..left.line + gone.1,
            new: right.line..right.line + came.1,
        }]);
    }
    let old = left.load(left.at..left.at + gone.0)?;
    let new = right.load(right.at..right.at + came.0)?;
    let moved = |range: Range<usize>, by: usize| range.start + by..range.end + by;
    let changes = diff::changes(&old, &new).into_iter();
    Ok(changes
        .map(|change| Change {
            old: moved(change.old, left.line),
            new: moved(change.new, right.line),
        })
        .collect())
}

/// A patch that is written while the changes are found.
struct Patch<'a> {
    old: Option<&'a Text>,
    new: Option<&'a Text>,
    context: usize,
    text: String,
    changes: Vec<Change>,
    /// Changes that stand too close together for a part of their own.
    near: Vec<Change>,
}

impl<'a> Patch<'a> {
    fn new(name: &str, old: Option<&'a Text>, new: Option<&'a Text>, context: usize) -> Patch<'a> {
        Patch {
            old,
            new,
            context,
            text: diff::head(name, old.is_some(), new.is_some()),
            changes: Vec::new(),
            near: Vec::new(),
        }
    }

    /// `false` when there is no more room.
    fn add(&mut self, change: Change) -> bool {
        let is_near = |last: &Change| change.old.start - last.old.end <= self.context * 2;
        if !self.near.last().is_none_or(is_near) {
            self.write();
        }
        self.near.push(change);
        self.text.len() < SHOWN
    }

    fn done(mut self, is_cut: bool) -> Compared {
        self.write();
        let is_full = self.text.len() > SHOWN;
        Compared {
            patch: if self.changes.is_empty() {
                String::new()
            } else {
                self.text
            },
            changes: self.changes,
            is_cut: is_cut || is_full,
        }
    }

    /// Write the changes that stand together, as far as there is room.
    fn write(&mut self) {
        let near = std::mem::take(&mut self.near);
        let (Some(first), Some(last)) = (near.first(), near.last()) else {
            return;
        };
        let lines = self.old.map_or(0, |text| {
            let whole = text.lines() as usize;
            // Behind the last line end there is no line.
            whole - usize::from(text.line_start(whole as u64 - 1) == text.len())
        });
        let before = self.context.min(first.old.start);
        let after = self.context.min(lines.saturating_sub(last.old.end));
        let end = last.old.end + after;
        let (old, new) = (first.old.start - before, first.new.start - before);
        let mut body = Body::default();
        let mut at = old;
        for change in &near {
            let none = |_| 0;
            let from = |index: usize| self.difference(change, index);
            body.add(' ', self.old, at..change.old.start, none);
            body.add('-', self.old, change.old.clone(), from);
            body.add('+', self.new, change.new.clone(), from);
            at = change.old.end;
        }
        body.add(' ', self.old, at..end, |_| 0);
        // An empty side is told by the line before it.
        let side = |start: usize, count: usize| match count {
            1 => format!("{}", start + 1),
            _ => format!("{},{count}", start + count.min(1)),
        };
        self.text.push_str(&format!(
            "@@ -{} +{} @@\n{}",
            side(old, body.old),
            side(new, body.new),
            body.text
        ));
        self.changes.extend(near);
    }

    /// Where in a line that is too long to be shown its counterpart differs.
    fn difference(&self, change: &Change, index: usize) -> u64 {
        let (Some(old), Some(new)) = (self.old, self.new) else {
            return 0;
        };
        if index >= change.old.len().min(change.new.len()) {
            return 0;
        }
        let a = old.line((change.old.start + index) as u64);
        let b = new.line((change.new.start + index) as u64);
        let length = (a.end - a.start).min(b.end - b.start);
        let mut same = 0;
        while (a.end - a.start).max(b.end - b.start) > LINE && same < length {
            let to = (same + STEP).min(length);
            let left = old.read(old.floor(a.start + same)..old.floor(a.start + to));
            let right = new.read(new.floor(b.start + same)..new.floor(b.start + to));
            let bytes = left.bytes().zip(right.bytes());
            let found = bytes.take_while(|(a, b)| a == b).count() as u64;
            same += found;
            if found == 0 || found < to - same.min(to) {
                break;
            }
        }
        same
    }
}

/// The lines of one part of a patch.
#[derive(Default)]
struct Body {
    text: String,
    old: usize,
    new: usize,
}

impl Body {
    /// Put in some lines of a text. `from` tells for one of them where its
    /// counterpart differs.
    fn add(
        &mut self,
        sign: char,
        text: Option<&Text>,
        lines: Range<usize>,
        from: impl Fn(usize) -> u64,
    ) {
        let Some(text) = text.filter(|_| !lines.is_empty()) else {
            return;
        };
        let mut at = text.line_start(lines.start as u64);
        // Many short lines are read at once.
        let (mut known, mut begins) = (String::new(), at);
        for index in 0..lines.len() {
            if self.text.len() > SHOWN {
                return;
            }
            let rest = |known: &str, begins: u64| {
                let rest = known.get((at - begins) as usize..)?;
                rest.find('\n').map(|end| rest[..end].to_string())
            };
            let found = rest(&known, begins).or_else(|| {
                (known, begins) = (text.read(at..text.floor(at + LINE * 16)), at);
                rest(&known, begins)
            });
            self.text.push(sign);
            let end = match found {
                Some(line) if line.len() as u64 <= LINE => {
                    self.text.push_str(&line);
                    at + line.len() as u64
                }
                _ => self.long(text, text.line((lines.start + index) as u64), from(index)),
            };
            self.text.push('\n');
            if end == text.len() {
                self.text.push_str("\\ No newline at end of file\n");
            }
            at = end + 1;
            self.old += usize::from(sign != '+');
            self.new += usize::from(sign != '-');
        }
    }

    /// Of a long line the part around `from`; returns where the line ends.
    fn long(&mut self, text: &Text, range: Range<u64>, from: u64) -> u64 {
        let start = if from > LINE / 2 {
            text.floor(range.start + from - LINE / 4)
        } else {
            range.start
        };
        let end = text.floor((start + LINE).min(range.end));
        if start > range.start {
            self.text.push_str("...");
        }
        self.text.push_str(&text.read(start..end));
        if end < range.end {
            self.text.push_str("...");
        }
        range.end
    }
}

#[cfg(test)]
mod tests {
    use super::super::document::tests::open;
    use super::super::document::{Document, Edit};
    use super::*;
    use crate::testing::Folder;

    /// Every text has a file of its own.
    fn text(name: &str, text: &str) -> Text {
        let folder = Folder::new(&format!("huge-compare-{name}"));
        Document::new(open(&folder, text)).text().clone()
    }

    fn lines(count: usize) -> String {
        (0..count).map(|line| format!("line {line}\n")).collect()
    }

    /// The same changes and the same patch as for texts in memory.
    fn same_as_small(old: &str, new: &str) -> Vec<Change> {
        let (a, b) = (text("old", old), text("new", new));
        let found = compare("a.log", Some(&a), Some(&b), 3, |_| true)
            .unwrap()
            .unwrap();
        assert!(!found.is_cut);
        assert_eq!(found.changes, diff::changes(old, new));
        let whole = diff::patch("a.log", Some(old), Some(new), 3);
        if !found.changes.is_empty() {
            assert_eq!(found.patch, whole);
        }
        found.changes
    }

    #[test]
    fn changes_are_the_same_as_in_small_texts() {
        let old = lines(60_000);
        assert_eq!(same_as_small(&old, &old), []);
        let new = old
            .replace("line 5\n", "line five\n")
            .replace("line 30000\nline 30001\n", "")
            .replace("line 50000\n", "line 50000\nnew\nlines\n")
            .replace("line 50004\n", "line four\n");
        assert_eq!(same_as_small(&old, &new).len(), 4);
        same_as_small(&old, &format!("first\n{old}"));
        same_as_small(&old, &format!("{old}last"));
        same_as_small("one\ntwo", "one\ntwo\n");
        same_as_small("one\n", "two\n");
    }

    #[test]
    fn a_large_block_that_was_moved_in_is_one_change() {
        let old = lines(60_000);
        let block: String = (0..50_000).map(|line| format!("new {line}\n")).collect();
        let new = old.replace("line 100\n", &format!("line 100\n{block}"));
        let (a, b) = (text("before", &old), text("after", &new));
        let found = compare("a.log", Some(&a), Some(&b), 3, |_| true)
            .unwrap()
            .unwrap();
        assert_eq!(found.changes.len(), 1);
        assert_eq!(found.changes[0].new, 101..50_101);
        assert!(found.patch.contains("@@ -99,6 +99,50006 @@"));
    }

    #[test]
    fn a_file_that_came_or_went_shows_its_beginning() {
        let only = text("came", &lines(600_000));
        let found = compare("a.log", None, Some(&only), 3, |_| true)
            .unwrap()
            .unwrap();
        assert!(
            found
                .patch
                .starts_with("diff --git a/a.log b/a.log\nnew file")
        );
        assert!(found.patch.contains("@@ -0,0 +1,"));
        assert!(found.is_cut && found.patch.len() < SHOWN + 10_000);
        let gone = text("gone", "one\ntwo\n");
        let found = compare("a.log", Some(&gone), None, 3, |_| true)
            .unwrap()
            .unwrap();
        assert_eq!(found.patch.matches("\n-").count(), 3);
        assert!(
            compare("a", Some(&gone), None, 3, |_| false)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn of_a_long_line_the_part_that_differs_is_shown() {
        let folder = Folder::new("huge-compare-line");
        let long = "\u{437}\u{43d}\u{430}\u{43a}".repeat(200_000);
        let mut document = Document::new(open(&folder, &format!("a\n{long}\nb\n")));
        let old = document.text().clone();
        let at = old.floor(1_000_000);
        document.edit(&[Edit::new(at..at, "HERE")], &[], &[]);
        let found = compare("a.json", Some(&old), Some(document.text()), 3, |_| true)
            .unwrap()
            .unwrap();
        assert_eq!(found.changes.len(), 1);
        assert!(found.patch.contains("HERE"));
        assert!(found.patch.len() < 20_000, "{}", found.patch.len());
    }
}
