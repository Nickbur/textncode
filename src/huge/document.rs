//! A text that can be changed without being in memory (spec 3.1 and 4.4): the
//! file as it was opened, what was typed since, and the steps back.

use super::pieces::{self, Change, From, Measure, Piece, Pieces, inverse, total};
use super::source::{self, Original, Size};
use crate::journal::Entry;
use std::collections::VecDeque;
use std::io::Result;
use std::ops::Range;
use std::sync::{Arc, RwLock};

/// Steps back that are kept.
const STEPS: usize = 1000;

/// Text that a saved file doesn't hold any more and that undo may ask for is
/// copied into memory, up to this much.
const COPIED: u64 = 16 * 1024 * 1024;

/// What was typed and put in, one behind the other. Nothing in it changes, so
/// the background reads it while more is typed.
#[derive(Debug, Default)]
pub struct Added(RwLock<String>);

impl Added {
    pub fn push(&self, text: &str) -> Piece {
        let mut all = self
            .0
            .write()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let start = all.len() as u64;
        all.push_str(text);
        Piece {
            from: From::Added,
            start,
            size: Size::of(text),
        }
    }

    pub fn read<T>(&self, range: Range<u64>, read: impl FnOnce(&str) -> T) -> T {
        let all = self
            .0
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        read(&all[range.start as usize..range.end as usize])
    }

    pub fn len(&self) -> u64 {
        self.0
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .len() as u64
    }
}

/// The text at one moment. A copy of it is cheap and stays as it is, so the
/// search and the saving work on one while the document goes on.
#[derive(Clone, Debug)]
pub struct Text {
    original: Arc<Original>,
    added: Arc<Added>,
    body: Pieces,
    /// What of the file follows the pieces untouched. Its end moves on while
    /// the file is still looked through.
    tail: Range<u64>,
    tail_size: Size,
}

impl Measure for Text {
    fn size_of(&self, from: From, range: Range<u64>) -> Size {
        match from {
            From::Original => self.original.size_of(range),
            From::Added => self.added.read(range, Size::of),
        }
    }
}

impl Text {
    pub fn new(original: Arc<Original>, added: Arc<Added>) -> Text {
        let mut text = Text {
            original,
            added,
            body: Pieces::default(),
            tail: 0..0,
            tail_size: Size::default(),
        };
        text.grow();
        text
    }

    /// The same once the whole file was looked through. Without this a text can
    /// miss its end.
    pub fn finished(mut self) -> Result<Text> {
        while !self.original.look_on(64 * 1024 * 1024)? {}
        self.grow();
        Ok(self)
    }

    /// Take in what was found of the file meanwhile.
    fn grow(&mut self) {
        let size = self.original.size();
        if size.bytes != self.tail.end {
            self.tail_size = size - self.original.size_before(self.tail.start);
            self.tail.end = size.bytes;
        }
    }

    pub fn original(&self) -> &Arc<Original> {
        &self.original
    }

    pub fn added(&self) -> &Arc<Added> {
        &self.added
    }

    pub fn size(&self) -> Size {
        self.body.size() + self.tail_size
    }

    pub fn len(&self) -> u64 {
        self.size().bytes
    }

    /// The number of lines, counting the last one that has no end.
    pub fn lines(&self) -> u64 {
        self.size().lines + 1
    }

    fn tail_piece(&self) -> Piece {
        Piece {
            from: From::Original,
            start: self.tail.start,
            size: self.tail_size,
        }
    }

    /// The change that makes this text of the file.
    pub fn as_change(&self) -> Change {
        let removed = Piece {
            from: From::Original,
            start: 0,
            size: self.original.size_before(self.tail.start),
        };
        Change {
            at: 0,
            removed: Some(removed)
                .filter(|piece| piece.size.bytes > 0)
                .into_iter()
                .collect(),
            inserted: self.part(0..self.body.size().bytes),
        }
    }

    /// The pieces of a part of the text.
    pub fn part(&self, range: Range<u64>) -> Vec<Piece> {
        self.parts(&[range]).remove(0)
    }

    pub fn parts(&self, ranges: &[Range<u64>]) -> Vec<Vec<Piece>> {
        let body = self.body.size().bytes;
        let inside: Vec<Range<u64>> = ranges
            .iter()
            .map(|range| range.start.min(body)..range.end.min(body))
            .collect();
        let mut found = self.body.parts(&inside, self);
        for (range, pieces) in ranges.iter().zip(&mut found) {
            if range.end > body && range.end > range.start {
                let start = self.tail.start + range.start.saturating_sub(body);
                let end = self.tail.start + (range.end - body);
                let size = self.size_of(From::Original, start..end);
                let from = From::Original;
                pieces::push(pieces, Piece { from, start, size });
            }
        }
        found
    }

    /// Hand a part of the text over bit by bit.
    pub fn show(&self, range: Range<u64>, mut each: impl FnMut(&str)) {
        self.each(range, |from, part| match from {
            From::Original => self.original.show(part, &mut each),
            From::Added => self.added.read(part, &mut each),
        });
    }

    /// The same for the background, which stops at the first failure.
    pub fn stream(
        &self,
        range: Range<u64>,
        mut each: impl FnMut(&str) -> Result<()>,
    ) -> Result<()> {
        let mut result = Ok(());
        self.each(range, |from, part| {
            if result.is_ok() {
                result = match from {
                    From::Original => self.original.stream(part, &mut each),
                    From::Added => self.added.read(part, &mut each),
                };
            }
        });
        result
    }

    /// Every part of the two texts that makes up `range`.
    pub fn each(&self, range: Range<u64>, mut each: impl FnMut(From, Range<u64>)) {
        let range = range.start..range.end.min(self.len());
        self.body.each(range.clone(), |piece, inside| {
            each(
                piece.from,
                piece.start + inside.start..piece.start + inside.end,
            );
        });
        let body = self.body.size().bytes;
        if range.end > body.max(range.start) {
            let start = self.tail.start + range.start.saturating_sub(body);
            each(From::Original, start..self.tail.start + (range.end - body));
        }
    }

    /// A part of the text for work in the background: past the cache, and with
    /// the failure of the disk.
    pub fn load(&self, range: Range<u64>) -> Result<String> {
        let mut part = String::with_capacity((range.end - range.start) as usize);
        self.stream(range, |text| {
            part.push_str(text);
            Ok(())
        })?;
        Ok(part)
    }

    pub fn read(&self, range: Range<u64>) -> String {
        let mut text = String::new();
        self.show(range, |part| text.push_str(part));
        text
    }

    /// The piece a search among the pieces found, or the tail.
    fn or_tail(&self, found: Option<(Piece, Size)>) -> (Piece, Size) {
        found.unwrap_or_else(|| (self.tail_piece(), self.body.size()))
    }

    /// How much is before a place.
    pub fn size_before(&self, offset: u64) -> Size {
        if offset >= self.len() {
            return self.size();
        }
        let (piece, before) = self.or_tail(self.body.at(offset));
        let to = piece.start + (offset - before.bytes);
        before + self.size_of(piece.from, piece.start..to)
    }

    /// The number of the line a place is in, from 0.
    pub fn line_of(&self, offset: u64) -> u64 {
        self.size_before(offset).lines
    }

    /// Where a line begins; the end of the text for one there isn't.
    pub fn line_start(&self, line: u64) -> u64 {
        if line == 0 {
            return 0;
        }
        if line > self.size().lines {
            return self.len();
        }
        let (piece, before) = self.or_tail(self.body.at_line(line));
        let inside = match piece.from {
            From::Original => {
                let skipped = self.original.size_before(piece.start).lines;
                self.original.line_start(skipped + line - before.lines) - piece.start
            }
            From::Added => self.added.read(piece.start..piece.end(), |text| {
                source::after_line(text, line - before.lines) as u64
            }),
        };
        before.bytes + inside
    }

    /// A line without its end.
    pub fn line(&self, line: u64) -> Range<u64> {
        let start = self.line_start(line);
        let next = self.line_start(line + 1);
        let has_end = line < self.size().lines;
        start..next - u64::from(has_end)
    }

    pub fn line_at(&self, offset: u64) -> Range<u64> {
        self.line(self.line_of(offset))
    }

    /// Where the character after `count` others begins.
    pub fn char_start(&self, count: u64) -> u64 {
        if count >= self.size().chars {
            return self.len();
        }
        let (piece, before) = self.or_tail(self.body.at_char(count));
        let inside = match piece.from {
            From::Original => {
                let skipped = self.original.size_before(piece.start).chars;
                self.original.char_start(skipped + count - before.chars) - piece.start
            }
            From::Added => self.added.read(piece.start..piece.end(), |text| {
                source::after_chars(text, count - before.chars) as u64
            }),
        };
        before.bytes + inside
    }

    /// The beginning of the letter a place lies in.
    pub fn floor(&self, offset: u64) -> u64 {
        if offset >= self.len() {
            return self.len();
        }
        let (piece, before) = self.or_tail(self.body.at(offset));
        let at = piece.start + (offset - before.bytes);
        let floor = match piece.from {
            From::Original => self.original.floor(at),
            From::Added => self.added.read(0..self.added.len(), |text| {
                source::floor(text, at as usize) as u64
            }),
        };
        before.bytes + floor.max(piece.start) - piece.start
    }

    /// The text after some changes, worked out in the background.
    pub fn changed(&self, changes: &[Change]) -> Text {
        let mut text = self.clone();
        text.apply(changes);
        text
    }

    fn apply(&mut self, changes: &[Change]) {
        // A change in the tail needs its beginning among the pieces.
        let end = changes
            .last()
            .map_or(0, |last| last.at + total(&last.removed).bytes);
        let body = self.body.size().bytes;
        if end > body {
            let middle = self.tail.start + (end - body);
            let size = self.size_of(From::Original, self.tail.start..middle);
            self.body.push(Piece {
                from: From::Original,
                start: self.tail.start,
                size,
            });
            self.tail.start = middle;
            self.tail_size = self.tail_size - size;
        }
        let mut pieces = std::mem::take(&mut self.body);
        pieces.apply(changes, self);
        self.body = pieces;
    }
}

/// Put `text` where `range` is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Edit {
    pub range: Range<u64>,
    pub text: String,
}

impl Edit {
    pub fn new(range: Range<u64>, text: impl Into<String>) -> Edit {
        Edit {
            range,
            text: text.into(),
        }
    }
}

/// A selection with the end that moves.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Selection {
    pub anchor: u64,
    pub head: u64,
}

impl Selection {
    pub fn caret(at: u64) -> Selection {
        Selection {
            anchor: at,
            head: at,
        }
    }

    pub fn range(&self) -> Range<u64> {
        self.anchor.min(self.head)..self.anchor.max(self.head)
    }

    pub fn is_empty(&self) -> bool {
        self.anchor == self.head
    }
}

/// What is undone at once.
#[derive(Clone, Debug)]
struct Step {
    /// One after the other; those of one entry at the same time.
    changes: Vec<Vec<Change>>,
    before: Vec<Selection>,
    after: Vec<Selection>,
}

/// The text with its history.
#[derive(Debug)]
pub struct Document {
    text: Text,
    done: VecDeque<Step>,
    undone: Vec<Step>,
    /// The next change joins the last step.
    is_open: bool,
    version: u64,
    /// How many steps lead to what is on the disk; `None` when none do.
    saved: Option<usize>,
    /// The same for the text that is being written now.
    saving: Option<usize>,
    /// What was changed since the writing began.
    later: Option<Vec<Vec<Change>>>,
    /// What happened since somebody asked, for the journal.
    news: Vec<Vec<Change>>,
}

impl Document {
    pub fn new(original: Arc<Original>) -> Document {
        Document::of(Text::new(original, Arc::default()))
    }

    fn of(text: Text) -> Document {
        Document {
            text,
            done: VecDeque::new(),
            undone: Vec::new(),
            is_open: false,
            version: 0,
            saved: Some(0),
            saving: None,
            later: None,
            news: Vec::new(),
        }
    }

    pub fn text(&self) -> &Text {
        &self.text
    }

    /// Take in what was found of the file meanwhile. No place moves by that.
    pub fn grow(&mut self) {
        self.text.grow();
    }

    /// The file was written to at its end by another program, and `original` is
    /// what it is now. Everything that was there stands where it stood.
    pub fn follow(&mut self, original: Arc<Original>) {
        self.text.original = original;
        self.text.grow();
        self.version += 1;
    }

    /// Everything that was typed, in the order of the text. Parts with text of
    /// the file between them are on lines of their own.
    pub fn typed(&self) -> String {
        let (mut typed, mut apart) = (String::new(), false);
        self.text.each(0..self.text.len(), |from, range| {
            if from == From::Original {
                apart = true;
                return;
            }
            if apart && !typed.is_empty() && !typed.ends_with('\n') {
                typed.push('\n');
            }
            apart = false;
            self.text.added.read(range, |text| typed.push_str(text));
        });
        typed
    }

    pub fn version(&self) -> u64 {
        self.version
    }

    pub fn is_dirty(&self) -> bool {
        self.saved != Some(self.done.len())
    }

    /// Change the text in places that stand in their order.
    pub fn edit(&mut self, edits: &[Edit], before: &[Selection], after: &[Selection]) {
        let ranges: Vec<Range<u64>> = edits.iter().map(|edit| edit.range.clone()).collect();
        let removed = self.text.parts(&ranges);
        let mut last: Option<(&str, Vec<Piece>)> = None;
        let mut changes = Vec::new();
        for (edit, removed) in edits.iter().zip(removed) {
            // The same words in many places are kept once.
            let inserted = match &last {
                Some((text, pieces)) if *text == edit.text => pieces.clone(),
                _ if edit.text.is_empty() => Vec::new(),
                _ => vec![self.text.added.push(&edit.text)],
            };
            last = Some((&edit.text, inserted.clone()));
            changes.push(Change {
                at: edit.range.start,
                removed,
                inserted,
            });
        }
        self.change(changes, before, after);
    }

    fn change(&mut self, changes: Vec<Change>, before: &[Selection], after: &[Selection]) {
        let is_empty = |change: &Change| change.removed.is_empty() && change.inserted.is_empty();
        if changes.iter().all(is_empty) {
            return;
        }
        let mut text = self.text.clone();
        text.apply(&changes);
        self.adopt(changes, text, before, after);
    }

    /// Changes that were worked out in the background, with the text they
    /// make of this one.
    pub fn adopt(
        &mut self,
        changes: Vec<Change>,
        text: Text,
        before: &[Selection],
        after: &[Selection],
    ) {
        self.text = text;
        self.text.grow();
        self.tell(&changes);
        self.undone.clear();
        let joins = self.is_open && !self.done.is_empty();
        // Steps that were taken back can't be gone any more, and the one that
        // is open now becomes another one.
        let reached = self.done.len() - usize::from(joins);
        self.move_marks(|steps| Some(steps).filter(|steps| *steps <= reached));
        if let Some(step) = self.done.back_mut().filter(|_| joins) {
            join(&mut step.changes, changes);
            step.after = after.to_vec();
        } else {
            self.done.push_back(Step {
                changes: vec![changes],
                before: before.to_vec(),
                after: after.to_vec(),
            });
            if self.done.len() > STEPS {
                self.done.pop_front();
                self.move_marks(|steps| steps.checked_sub(1));
            }
        }
        self.is_open = true;
    }

    fn run(&mut self, changes: &[Change]) {
        self.text.apply(changes);
        self.tell(changes);
    }

    fn tell(&mut self, changes: &[Change]) {
        self.version += 1;
        self.news.push(changes.to_vec());
        if let Some(later) = &mut self.later {
            later.push(changes.to_vec());
        }
    }

    fn move_marks(&mut self, change: impl Fn(usize) -> Option<usize>) {
        self.saved = self.saved.and_then(&change);
        self.saving = self.saving.and_then(&change);
    }

    /// The next change is a step of its own.
    pub fn close_step(&mut self) {
        self.is_open = false;
    }

    /// Take the last step back; the selections it began with.
    pub fn undo(&mut self) -> Option<Vec<Selection>> {
        let step = self.done.pop_back()?;
        for changes in step.changes.iter().rev() {
            self.run(&inverse(changes));
        }
        let before = step.before.clone();
        self.undone.push(step);
        self.is_open = false;
        Some(before)
    }

    pub fn redo(&mut self) -> Option<Vec<Selection>> {
        let step = self.undone.pop()?;
        for changes in &step.changes {
            self.run(changes);
        }
        let after = step.after.clone();
        self.done.push_back(step);
        self.is_open = false;
        Some(after)
    }

    /// The changes since the last call, in their order.
    pub fn take_news(&mut self) -> Vec<Vec<Change>> {
        std::mem::take(&mut self.news)
    }

    /// A file with the changes of another run, out of their journal. What came
    /// before can't be undone.
    pub fn brought_back(original: Arc<Original>, entries: &[Entry]) -> Document {
        let mut document = Document::new(original);
        for entry in entries {
            match entry {
                Entry::Added(text) => document.bring_added(text),
                Entry::Changes(changes) => document.replay(changes),
                _ => {}
            }
        }
        document
    }

    /// Changes from a journal: the text goes on, the history doesn't.
    fn replay(&mut self, changes: &[Change]) {
        self.text.apply(changes);
        self.version += 1;
        self.saved = None;
    }

    /// What was typed in another run.
    fn bring_added(&mut self, text: &str) {
        self.text.added.push(text);
    }

    /// The text as it is now is going to be written.
    pub fn begin_saving(&mut self) -> Text {
        self.is_open = false;
        self.saving = Some(self.done.len());
        self.later = Some(Vec::new());
        self.text.clone()
    }

    pub fn fail_saving(&mut self) {
        (self.saving, self.later) = (None, None);
    }

    /// The text of [`Document::begin_saving`] is on the disk, and `original`
    /// is that file. What was changed since is done once more on top of it.
    pub fn end_saving(&mut self, original: Arc<Original>) {
        let old = self.text.clone();
        self.forget_file(&old);
        let mut text = Text::new(original, old.added.clone());
        for mut changes in self.later.take().unwrap_or_default() {
            for change in &mut changes {
                keep(&mut change.inserted, &old, u64::MAX);
            }
            let ranges: Vec<Range<u64>> = changes
                .iter()
                .map(|change| change.at..change.at + total(&change.removed).bytes)
                .collect();
            for (change, removed) in changes.iter_mut().zip(text.parts(&ranges)) {
                change.removed = removed;
            }
            text.apply(&changes);
        }
        self.text = text;
        self.saved = self.saving.take();
        self.is_open = false;
    }

    /// The history names parts of a file that is not there any more: copy
    /// them, and let the steps go that are too large for it.
    fn forget_file(&mut self, old: &Text) {
        let mut left = COPIED;
        let mut fits = |step: &mut Step| {
            for change in step.changes.iter_mut().flatten() {
                for pieces in [&mut change.removed, &mut change.inserted] {
                    match keep(pieces, old, left) {
                        Some(copied) => left -= copied,
                        None => return false,
                    }
                }
            }
            true
        };
        let gone = self
            .done
            .iter_mut()
            .rposition(|step| !fits(step))
            .map_or(0, |at| at + 1);
        self.done.drain(..gone);
        let gone_after = self
            .undone
            .iter_mut()
            .rposition(|step| !fits(step))
            .map_or(0, |at| at + 1);
        self.undone.drain(..gone_after);
        self.move_marks(|steps| steps.checked_sub(gone));
    }
}

/// Turn parts of the file into parts of what was typed. `None` when they are
/// longer than `most`.
fn keep(pieces: &mut [Piece], old: &Text, most: u64) -> Option<u64> {
    let of_file = |piece: &&Piece| piece.from == From::Original;
    let length = pieces
        .iter()
        .filter(of_file)
        .map(|piece| piece.size.bytes)
        .sum();
    if length > most {
        return None;
    }
    for piece in pieces
        .iter_mut()
        .filter(|piece| piece.from == From::Original)
    {
        let mut text = String::new();
        old.original
            .show(piece.start..piece.end(), |part| text.push_str(part));
        *piece = old.added.push(&text);
    }
    Some(length)
}

/// Letters typed one after the other become one change.
fn join(steps: &mut Vec<Vec<Change>>, changes: Vec<Change>) {
    let last = match steps.last_mut() {
        Some(last) if last.len() == changes.len() => last,
        _ => {
            steps.push(changes);
            return;
        }
    };
    let mut grown = 0;
    let follows = last.iter().zip(&changes).all(|(old, new)| {
        grown += total(&old.inserted).bytes;
        new.removed.is_empty() && old.removed.is_empty() && new.at == old.at + grown
    });
    if !follows {
        steps.push(changes);
        return;
    }
    for (old, new) in last.iter_mut().zip(changes) {
        for piece in new.inserted {
            pieces::push(&mut old.inserted, piece);
        }
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::testing::Folder;
    use crate::text::encoding::Charset;

    /// A file of some 300 KB with letters of one to four bytes.
    pub fn sample() -> String {
        let line =
            // unslop-allow: a letter of four bytes is tested
            |n: usize| format!("{n} berth \u{43f}\u{440}\u{438}\u{447}\u{430}\u{43b} \u{1F6A2}\n");
        (0..8000).map(line).collect()
    }

    pub fn open(folder: &Folder, text: &str) -> Arc<Original> {
        let path = folder.write("a.txt", text);
        let original = Original::open(&path, None, Charset::UTF8).unwrap();
        while !original.look_on(1).unwrap() {}
        Arc::new(original)
    }

    pub fn whole(document: &Document) -> String {
        document.text().read(0..document.text().len())
    }

    /// The same edits on a string.
    fn change(text: &mut String, edits: &[Edit]) {
        for edit in edits.iter().rev() {
            text.replace_range(
                edit.range.start as usize..edit.range.end as usize,
                &edit.text,
            );
        }
    }

    fn edits(text: &str, seed: u64) -> Vec<Edit> {
        let mut at = seed.wrapping_mul(2_654_435_761);
        let mut place = || {
            at = at.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(7);
            let place = (at >> 30) % (text.len() as u64 + 1);
            source::floor(text, place as usize) as u64
        };
        let mut ends = [place(), place(), place(), place()];
        ends.sort_unstable();
        let new = [
            "",
            "\n",
            "\u{43a}\u{430}\u{442}\u{435}\u{440}",
            "two\nlines",
        ];
        vec![
            Edit::new(ends[0]..ends[1].min(ends[0] + 400), new[seed as usize % 4]),
            Edit::new(ends[2]..ends[3], new[(seed as usize + 1) % 4]),
        ]
        .into_iter()
        .map(|edit| {
            Edit::new(
                edit.range.start..source::floor(text, edit.range.end as usize) as u64,
                edit.text,
            )
        })
        .collect()
    }

    #[test]
    fn a_changed_document_reads_like_a_changed_string() {
        let folder = Folder::new("huge-document");
        let mut text = sample();
        let mut document = Document::new(open(&folder, &text));
        assert!(document.text().as_change().inserted.is_empty() && !document.is_dirty());
        let mut history = vec![text.clone()];
        for seed in 0..40 {
            let edits = edits(&text, seed);
            change(&mut text, &edits);
            document.edit(&edits, &[], &[]);
            document.close_step();
            assert!(whole(&document) == text, "step {seed}");
            let now = document.text();
            assert_eq!(now.size(), Size::of(&text));
            for share in 0..5 {
                let at = source::floor(&text, text.len() * share / 4);
                let size = Size::of(&text[..at]);
                assert_eq!(now.size_before(at as u64), size);
                assert_eq!(now.char_start(size.chars), at as u64);
                assert_eq!(now.floor(at as u64), at as u64);
                let line = now.line_at(at as u64);
                let start = text[..at].rfind('\n').map_or(0, |at| at + 1);
                let end = text[at..].find('\n').map_or(text.len(), |end| at + end);
                assert_eq!(line, start as u64..end as u64);
            }
            history.push(text.clone());
        }
        for before in history.iter().rev().skip(1) {
            document.undo().unwrap();
            assert!(whole(&document) == *before);
        }
        assert!(document.undo().is_none() && !document.is_dirty());
        for after in &history[1..] {
            document.redo().unwrap();
            assert!(whole(&document) == *after);
        }
        assert!(document.redo().is_none() && document.is_dirty());
    }

    #[test]
    fn a_word_is_one_step_and_a_moved_caret_begins_another() {
        let folder = Folder::new("huge-steps");
        let mut document = Document::new(open(&folder, "one\ntwo\n"));
        let type_at = |document: &mut Document, places: [u64; 2], letter: &str| {
            let edits = places.map(|at| Edit::new(at..at, letter));
            document.edit(
                &edits,
                &[Selection::caret(places[0])],
                &[Selection::caret(places[1])],
            );
        };
        type_at(&mut document, [0, 4], "a");
        type_at(&mut document, [1, 6], "b");
        type_at(&mut document, [2, 8], "c");
        assert_eq!(whole(&document), "abcone\nabctwo\n");
        assert_eq!(document.done[0].changes.len(), 1, "joined");
        document.close_step();
        type_at(&mut document, [0, 1], "-");
        assert_eq!(document.done.len(), 2);
        document.undo();
        assert_eq!(document.undo(), Some(vec![Selection::caret(0)]));
        assert_eq!(whole(&document), "one\ntwo\n");
        assert_eq!(document.redo(), Some(vec![Selection::caret(8)]));
        document.edit(&[Edit::new(0..0, "")], &[], &[]);
        assert_eq!(document.done.len(), 1, "nothing was changed");
        assert_eq!(document.take_news().len(), 4 + 2 + 1);
    }

    #[test]
    fn what_is_typed_while_the_file_is_read_stays_in_its_place() {
        let folder = Folder::new("huge-growing");
        let text = "line of a log\n".repeat(200_000);
        let path = folder.write("a.log", &text);
        let original = Arc::new(Original::open(&path, None, Charset::UTF8).unwrap());
        let mut document = Document::new(original.clone());
        let known = document.text().len();
        assert!(known < text.len() as u64);
        document.edit(
            &[Edit::new(5..5, "typed"), Edit::new(known..known, "end")],
            &[],
            &[],
        );
        while !original.look_on(1).unwrap() {
            document.grow();
        }
        document.grow();
        let mut expected = text.clone();
        expected.insert_str(known as usize, "end");
        expected.insert_str(5, "typed");
        assert!(whole(&document) == expected);
        assert_eq!(document.text().lines(), 200_001);
        document.undo();
        assert!(whole(&document) == text);
    }

    #[test]
    fn saving_changes_the_file_below_and_keeps_the_steps() {
        let folder = Folder::new("huge-rebase");
        let text = sample();
        let mut document = Document::new(open(&folder, &text));
        document.edit(&[Edit::new(0..2, "first ")], &[], &[]);
        document.close_step();
        document.edit(&[Edit::new(50..100_000, "")], &[], &[]);
        let saved = document.begin_saving();
        let written = saved.read(0..saved.len());
        // The work goes on while the file is written.
        document.edit(&[Edit::new(6..6, "later ")], &[], &[]);
        let now = whole(&document);
        document.end_saving(open(&folder, &written));
        assert!(whole(&document) == now && document.is_dirty());
        assert_eq!(document.done.len(), 3);
        document.undo();
        assert!(whole(&document) == written && !document.is_dirty());
        document.undo();
        document.undo();
        assert!(whole(&document) == text, "from the copies of what is gone");
        assert!(document.is_dirty());
        while document.redo().is_some() {}
        assert!(whole(&document) == now);
        // Another branch of the history doesn't lead to what was saved.
        document.undo();
        document.begin_saving();
        document.undo();
        document.edit(&[Edit::new(0..0, "x")], &[], &[]);
        let now = whole(&document);
        document.end_saving(open(&folder, &written));
        assert!(whole(&document) == now);
        document.close_step();
        document.edit(&[Edit::new(0..0, "y")], &[], &[]);
        assert!(document.is_dirty());
        document.begin_saving();
        document.fail_saving();
        assert!(document.is_dirty());
    }

    #[test]
    fn steps_that_hold_too_much_of_a_replaced_file_are_let_go() {
        let folder = Folder::new("huge-forget");
        let text = "0123456789abcde\n".repeat(COPIED as usize / 16 + 10);
        let mut document = Document::new(open(&folder, &text));
        document.edit(&[Edit::new(0..1, "x")], &[], &[]);
        document.close_step();
        document.edit(&[Edit::new(10..COPIED + 20, "")], &[], &[]);
        document.close_step();
        document.edit(&[Edit::new(0..1, "y")], &[], &[]);
        let saved = document.begin_saving();
        let written = saved.read(0..saved.len());
        document.end_saving(open(&folder, &written));
        assert_eq!(document.done.len(), 1);
        assert!(!document.is_dirty());
        document.undo();
        assert!(whole(&document).starts_with("x12"));
    }

    #[test]
    fn the_history_has_an_end() {
        let folder = Folder::new("huge-history");
        let mut document = Document::new(open(&folder, "a"));
        for _ in 0..STEPS + 5 {
            document.edit(&[Edit::new(0..0, "x")], &[], &[]);
            document.close_step();
        }
        assert_eq!(document.done.len(), STEPS);
        while document.undo().is_some() {}
        assert_eq!(whole(&document), "xxxxxa");
        assert!(document.is_dirty(), "the way to the file is gone");
    }
}
