//! A text put together from parts of other texts: what is left of the file,
//! and what was typed (spec 3.1). A change takes as long in a file of
//! gigabytes as in a small one.

use super::source::Size;
use std::ops::Range;
use std::sync::Arc;

/// Pieces of one chunk before it is divided.
const CHUNK: usize = 256;

/// So many places are changed where they are, more of them in one pass.
const FEW: usize = 64;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum From {
    Original,
    /// What was typed or put in since.
    Added,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Piece {
    pub from: From,
    pub start: u64,
    pub size: Size,
}

impl Piece {
    pub fn end(&self) -> u64 {
        self.start + self.size.bytes
    }

    /// Whether `next` goes on where this one ends, so that one will do.
    fn goes_on(&self, next: &Piece) -> bool {
        self.from == next.from && self.end() == next.start
    }
}

/// Counts what a part of one of the texts holds.
pub trait Measure {
    fn size_of(&self, from: From, range: Range<u64>) -> Size;

    fn split(&self, piece: &Piece, at: u64) -> (Piece, Piece) {
        let middle = piece.start + at;
        let first = self.size_of(piece.from, piece.start..middle);
        (
            Piece {
                size: first,
                ..*piece
            },
            Piece {
                start: middle,
                size: piece.size - first,
                ..*piece
            },
        )
    }
}

#[derive(Clone, Debug, Default)]
struct Chunk {
    size: Size,
    pieces: Vec<Piece>,
}

impl Chunk {
    fn of(pieces: Vec<Piece>) -> Arc<Chunk> {
        let size = total(&pieces);
        Arc::new(Chunk { size, pieces })
    }
}

pub fn total(pieces: &[Piece]) -> Size {
    pieces
        .iter()
        .fold(Size::default(), |sum, piece| sum + piece.size)
}

/// Put a piece behind others, joined with the last one when it can be.
pub fn push(pieces: &mut Vec<Piece>, piece: Piece) {
    if piece.size.bytes == 0 {
        return;
    }
    match pieces.last_mut() {
        Some(last) if last.goes_on(&piece) => last.size += piece.size,
        _ => pieces.push(piece),
    }
}

/// A part of a text that is replaced, in the offsets before any change of the
/// same step.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Change {
    pub at: u64,
    pub removed: Vec<Piece>,
    pub inserted: Vec<Piece>,
}

/// The pieces in their order. A copy shares them, so it costs next to nothing.
#[derive(Clone, Debug, Default)]
pub struct Pieces {
    size: Size,
    chunks: Vec<Arc<Chunk>>,
}

impl Pieces {
    pub fn size(&self) -> Size {
        self.size
    }

    pub fn push(&mut self, piece: Piece) {
        if piece.size.bytes == 0 {
            return;
        }
        self.size += piece.size;
        match self.chunks.last_mut() {
            Some(chunk) if chunk.pieces.len() < CHUNK => {
                let chunk = Arc::make_mut(chunk);
                chunk.size += piece.size;
                push(&mut chunk.pieces, piece);
            }
            _ => self.chunks.push(Chunk::of(vec![piece])),
        }
    }

    /// The first piece for which `is_past` holds of the size up to its end,
    /// with the size before it.
    fn find(&self, is_past: impl Fn(Size) -> bool) -> Option<(usize, usize, Size)> {
        let mut before = Size::default();
        for (number, chunk) in self.chunks.iter().enumerate() {
            if !is_past(before + chunk.size) {
                before += chunk.size;
                continue;
            }
            for (index, piece) in chunk.pieces.iter().enumerate() {
                if is_past(before + piece.size) {
                    return Some((number, index, before));
                }
                before += piece.size;
            }
        }
        None
    }

    /// The piece at `offset` and the size of everything before it.
    pub fn at(&self, offset: u64) -> Option<(Piece, Size)> {
        let (chunk, index, before) = self.find(|size| size.bytes > offset)?;
        Some((self.chunks[chunk].pieces[index], before))
    }

    /// The piece with the `line`-th line end.
    pub fn at_line(&self, line: u64) -> Option<(Piece, Size)> {
        let (chunk, index, before) = self.find(|size| size.lines >= line)?;
        Some((self.chunks[chunk].pieces[index], before))
    }

    /// The piece with the character after `count` others.
    pub fn at_char(&self, count: u64) -> Option<(Piece, Size)> {
        let (chunk, index, before) = self.find(|size| size.chars > count)?;
        Some((self.chunks[chunk].pieces[index], before))
    }

    /// The pieces of a part, cut at its ends.
    pub fn part(&self, range: Range<u64>, measure: &impl Measure) -> Vec<Piece> {
        let mut found = Vec::new();
        self.each(range, |piece, inside| {
            let mut piece = piece;
            if inside.end < piece.size.bytes {
                piece = measure.split(&piece, inside.end).0;
            }
            if inside.start > 0 {
                piece = measure.split(&piece, inside.start).1;
            }
            push(&mut found, piece);
        });
        found
    }

    /// The same for many parts that stand in their order.
    pub fn parts(&self, ranges: &[Range<u64>], measure: &impl Measure) -> Vec<Vec<Piece>> {
        if ranges.len() <= FEW {
            return ranges
                .iter()
                .map(|range| self.part(range.clone(), measure))
                .collect();
        }
        let mut found = vec![Vec::new(); ranges.len()];
        let (mut at, mut next) = (0, 0);
        for piece in self.chunks.iter().flat_map(|chunk| &chunk.pieces) {
            let mut rest = *piece;
            while let Some(range) = ranges.get(next) {
                let end = at + rest.size.bytes;
                if range.end <= at {
                    next += 1;
                    continue;
                }
                if range.start >= end {
                    break;
                }
                if range.start > at {
                    rest = measure.split(&rest, range.start - at).1;
                    at = range.start;
                }
                if range.end >= end {
                    push(&mut found[next], rest);
                    break;
                }
                let (inside, after) = measure.split(&rest, range.end - at);
                push(&mut found[next], inside);
                (rest, at) = (after, range.end);
                next += 1;
            }
            at += rest.size.bytes;
        }
        found
    }

    /// Every piece that has something of `range`, with the part of it.
    pub fn each(&self, range: Range<u64>, mut each: impl FnMut(Piece, Range<u64>)) {
        if range.is_empty() {
            return;
        }
        let Some((mut number, mut index, before)) = self.find(|size| size.bytes > range.start)
        else {
            return;
        };
        let mut at = before.bytes;
        while let Some(chunk) = self.chunks.get(number) {
            for piece in &chunk.pieces[index..] {
                if at >= range.end {
                    return;
                }
                let inside = range.start.saturating_sub(at)..(range.end - at).min(piece.size.bytes);
                each(*piece, inside);
                at += piece.size.bytes;
            }
            (number, index) = (number + 1, 0);
        }
    }

    /// Replace parts that stand in their order and don't overlap.
    pub fn apply(&mut self, changes: &[Change], measure: &impl Measure) {
        if changes.len() <= FEW {
            for change in changes.iter().rev() {
                self.replace(change, measure);
            }
        } else {
            self.rebuild(changes, measure);
        }
    }

    fn replace(&mut self, change: &Change, measure: &impl Measure) {
        let removed = total(&change.removed).bytes;
        let end = change.at + removed;
        let Some((first, index, before)) = self.find(|size| size.bytes > change.at) else {
            for piece in &change.inserted {
                self.push(*piece);
            }
            return;
        };
        let mut pieces: Vec<Piece> = self.chunks[first].pieces[..index].to_vec();
        let piece = self.chunks[first].pieces[index];
        if change.at > before.bytes {
            push(
                &mut pieces,
                measure.split(&piece, change.at - before.bytes).0,
            );
        }
        for piece in &change.inserted {
            push(&mut pieces, *piece);
        }
        // What is left of the piece the part ends in, and the rest of its
        // chunk.
        let (mut number, mut index, mut at) = (first, index, before.bytes);
        while let Some(chunk) = self.chunks.get(number) {
            while let Some(piece) = chunk.pieces.get(index)
                && at + piece.size.bytes <= end
            {
                at += piece.size.bytes;
                index += 1;
            }
            if index < chunk.pieces.len() {
                break;
            }
            (number, index) = (number + 1, 0);
        }
        let mut last = number;
        if let Some(chunk) = self.chunks.get(number) {
            let rest = &chunk.pieces[index..];
            let cut = end.saturating_sub(at);
            if cut > 0 {
                push(&mut pieces, measure.split(&rest[0], cut).1);
            } else {
                push(&mut pieces, rest[0]);
            }
            pieces.extend_from_slice(&rest[1..]);
            last += 1;
        }
        let last = last.min(self.chunks.len());
        let old = self.chunks[first..last]
            .iter()
            .fold(Size::default(), |sum, chunk| sum + chunk.size);
        let new = total(&pieces);
        self.size = self.size - old + new;
        let chunks: Vec<Arc<Chunk>> = if pieces.len() <= 2 * CHUNK {
            Some(pieces)
                .filter(|pieces| !pieces.is_empty())
                .map(Chunk::of)
                .into_iter()
                .collect()
        } else {
            pieces
                .chunks(CHUNK)
                .map(|part| Chunk::of(part.to_vec()))
                .collect()
        };
        self.chunks.splice(first..last, chunks);
    }

    fn rebuild(&mut self, changes: &[Change], measure: &impl Measure) {
        let old = std::mem::take(self);
        let mut changes = changes.iter().peekable();
        // Where the old text is read, and up to where it is left out.
        let (mut at, mut skipped) = (0, 0);
        for piece in old.chunks.iter().flat_map(|chunk| &chunk.pieces) {
            let mut rest = *piece;
            let end = at + rest.size.bytes;
            loop {
                if skipped >= end {
                    at = end;
                    break;
                }
                if skipped > at {
                    rest = measure.split(&rest, skipped - at).1;
                    at = skipped;
                }
                let Some(change) = changes.next_if(|change| change.at < end) else {
                    self.push(rest);
                    at = end;
                    break;
                };
                if change.at > at {
                    let (before, after) = measure.split(&rest, change.at - at);
                    self.push(before);
                    (rest, at) = (after, change.at);
                }
                for piece in &change.inserted {
                    self.push(*piece);
                }
                skipped = change.at + total(&change.removed).bytes;
            }
        }
        for piece in changes.flat_map(|change| &change.inserted) {
            self.push(*piece);
        }
    }
}

/// The change that takes `changes` back.
pub fn inverse(changes: &[Change]) -> Vec<Change> {
    let mut grown: i128 = 0;
    changes
        .iter()
        .map(|change| {
            let at = (i128::from(change.at) + grown) as u64;
            grown += i128::from(total(&change.inserted).bytes)
                - i128::from(total(&change.removed).bytes);
            Change {
                at,
                removed: change.inserted.clone(),
                inserted: change.removed.clone(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Two texts in memory, and what a text of pieces should be.
    struct Texts {
        original: String,
        added: String,
    }

    impl Measure for Texts {
        fn size_of(&self, from: From, range: Range<u64>) -> Size {
            Size::of(&self.text(from)[range.start as usize..range.end as usize])
        }
    }

    impl Texts {
        fn text(&self, from: From) -> &str {
            match from {
                From::Original => &self.original,
                From::Added => &self.added,
            }
        }

        fn read(&self, pieces: &[Piece]) -> String {
            let text =
                |piece: &Piece| &self.text(piece.from)[piece.start as usize..piece.end() as usize];
            pieces.iter().map(text).collect()
        }

        fn add(&mut self, text: &str) -> Vec<Piece> {
            let start = self.added.len() as u64;
            self.added.push_str(text);
            let size = Size::of(text);
            let piece = Piece {
                from: From::Added,
                start,
                size,
            };
            (size.bytes > 0).then_some(piece).into_iter().collect()
        }
    }

    /// Numbers that look like chance and are the same in every run.
    struct Dice(u64);

    impl Dice {
        fn below(&mut self, most: u64) -> u64 {
            self.0 = self
                .0
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1);
            (self.0 >> 33) % most.max(1)
        }
    }

    fn start() -> (Texts, Pieces, String) {
        let original: String = (0..500).map(|n| format!("berth {n}\n")).collect();
        let texts = Texts {
            original: original.clone(),
            added: String::new(),
        };
        let mut pieces = Pieces::default();
        pieces.push(Piece {
            from: From::Original,
            start: 0,
            size: Size::of(&original),
        });
        (texts, pieces, original)
    }

    fn whole(pieces: &Pieces, texts: &Texts) -> String {
        texts.read(&pieces.part(0..pieces.size().bytes, texts))
    }

    /// One step with `count` changes, done to the pieces and to a string.
    fn step(
        count: u64,
        dice: &mut Dice,
        texts: &mut Texts,
        pieces: &mut Pieces,
        text: &mut String,
    ) -> Vec<Change> {
        let mut ends: Vec<u64> = (0..count * 2)
            .map(|_| dice.below(text.len() as u64 + 1))
            .collect();
        ends.sort_unstable();
        let ranges: Vec<Range<u64>> = ends.chunks(2).map(|pair| pair[0]..pair[1]).collect();
        let removed = pieces.parts(&ranges, texts);
        let mut changes = Vec::new();
        for (range, removed) in ranges.iter().zip(removed) {
            let there = &text[range.start as usize..range.end as usize];
            assert_eq!(texts.read(&removed), there);
            let new = ["", "x", "new\nline\n"][dice.below(3) as usize];
            let inserted = texts.add(new);
            changes.push(Change {
                at: range.start,
                removed,
                inserted,
            });
        }
        for change in changes.iter().rev() {
            let range = change.at as usize..(change.at + total(&change.removed).bytes) as usize;
            text.replace_range(range, &texts.read(&change.inserted));
        }
        pieces.apply(&changes, texts);
        changes
    }

    #[test]
    fn any_changes_make_the_text_they_should_and_can_be_taken_back() {
        let mut dice = Dice(11);
        for count in [1, 3, 200] {
            let (mut texts, mut pieces, mut text) = start();
            let mut done = Vec::new();
            for _ in 0..60 {
                let before = text.clone();
                let changes = step(count, &mut dice, &mut texts, &mut pieces, &mut text);
                assert_eq!(whole(&pieces, &texts), text);
                assert_eq!(pieces.size(), Size::of(&text));
                done.push((before, inverse(&changes)));
            }
            for (before, back) in done.iter().rev() {
                pieces.apply(back, &texts);
                assert_eq!(whole(&pieces, &texts), *before);
            }
            assert_eq!(pieces.chunks.len(), 1, "one piece again");
            assert_eq!(inverse(&inverse(&done[0].1)), done[0].1);
        }
    }

    #[test]
    fn places_are_found_by_offset_line_and_character() {
        let (mut texts, mut pieces, mut text) = start();
        step(300, &mut Dice(3), &mut texts, &mut pieces, &mut text);
        assert!(pieces.chunks.len() > 1);
        for offset in [0, 1, 700, text.len() as u64 - 1] {
            let (piece, before) = pieces.at(offset).unwrap();
            assert!(before.bytes <= offset && offset < before.bytes + piece.size.bytes);
            assert_eq!(before, Size::of(&text[..before.bytes as usize]));
        }
        assert!(pieces.at(text.len() as u64).is_none());
        let lines = text.matches('\n').count() as u64;
        let (piece, before) = pieces.at_line(lines).unwrap();
        assert!(before.lines < lines && before.lines + piece.size.lines >= lines);
        assert!(pieces.at_line(lines + 1).is_none());
        let (_, before) = pieces.at_char(50).unwrap();
        assert!(before.chars <= 50);
        assert!(pieces.part(5..5, &texts).is_empty());
    }

    #[test]
    fn what_is_typed_stays_one_piece() {
        let (mut texts, mut pieces, _) = start();
        for (index, letter) in ["a", "b", "c"].iter().enumerate() {
            let inserted = texts.add(letter);
            let change = Change {
                at: 8 + index as u64,
                removed: Vec::new(),
                inserted,
            };
            pieces.apply(&[change], &texts);
        }
        assert_eq!(pieces.chunks[0].pieces.len(), 3);
        assert_eq!(texts.read(&pieces.part(8..11, &texts)), "abc");
    }
}
