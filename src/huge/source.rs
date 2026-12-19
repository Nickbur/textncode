//! The text of a file that is not read into memory (spec 3.1). The file is
//! looked through once; what is kept of it is one entry for every 64 KB, and a
//! part of the text is read again whenever it is shown.

use crate::files::disk::Stamp;
use crate::text::encoding::{self, Charset, Format, LineEnding};
use std::fs::File;
use std::hash::{DefaultHasher, Hasher as _};
use std::io::{Error, ErrorKind, Result};
use std::ops::{Add, AddAssign, Range, Sub};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, RwLock, RwLockReadGuard};

/// About so much of the file is one block.
pub const BLOCK: usize = 64 * 1024;

/// So much is read at once while the file is looked through.
const STEP: usize = 1024 * 1024;

/// Blocks that stay decoded: a few screens, and the places one jumps between.
const KEPT: usize = 48;

/// How long a part of a text is. A line counts by its end, so the last line of
/// a text is not among them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Size {
    pub bytes: u64,
    pub lines: u64,
    pub chars: u64,
}

impl Size {
    pub fn of(text: &str) -> Size {
        Size {
            bytes: text.len() as u64,
            lines: memchr::memchr_iter(b'\n', text.as_bytes()).count() as u64,
            chars: text.chars().count() as u64,
        }
    }
}

impl Add for Size {
    type Output = Size;

    fn add(self, other: Size) -> Size {
        Size {
            bytes: self.bytes + other.bytes,
            lines: self.lines + other.lines,
            chars: self.chars + other.chars,
        }
    }
}

impl AddAssign for Size {
    fn add_assign(&mut self, other: Size) {
        *self = *self + other;
    }
}

impl Sub for Size {
    type Output = Size;

    fn sub(self, other: Size) -> Size {
        Size {
            bytes: self.bytes - other.bytes,
            lines: self.lines - other.lines,
            chars: self.chars - other.chars,
        }
    }
}

/// The offset after the `line`-th newline of `text`, counted from 1.
pub fn after_line(text: &str, line: u64) -> usize {
    if line == 0 {
        return 0;
    }
    memchr::memchr_iter(b'\n', text.as_bytes())
        .nth(line as usize - 1)
        .map_or(text.len(), |at| at + 1)
}

/// The offset of the `count`-th character of `text`.
pub fn after_chars(text: &str, count: u64) -> usize {
    text.char_indices()
        .nth(count as usize)
        .map_or(text.len(), |(at, _)| at)
}

/// Where a block begins in the file, and how much text is before it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Block {
    raw: u64,
    before: Size,
}

/// What is known of the file so far. It grows while the file is looked
/// through, and never changes what it said before.
#[derive(Clone, Debug)]
pub struct Index {
    charset: Charset,
    /// The encoding was chosen or marked, not guessed.
    is_sure: bool,
    blocks: Vec<Block>,
    end: Block,
    /// Line ends of each kind: LF, CRLF, CR.
    endings: [u64; 3],
    is_lossy: bool,
    is_done: bool,
    /// What was read and is not long enough for a block yet.
    rest: Vec<u8>,
    /// The first block and the last one, to tell them from others.
    prints: [u64; 2],
}

impl Index {
    /// `start` is where the text begins, after the byte order mark.
    pub fn new(charset: Charset, is_sure: bool, start: u64) -> Index {
        let first = Block {
            raw: start,
            before: Size::default(),
        };
        Index {
            charset,
            is_sure,
            blocks: Vec::new(),
            end: first,
            endings: [0; 3],
            is_lossy: false,
            is_done: false,
            rest: Vec::new(),
            prints: [0; 2],
        }
    }

    /// The next bytes of the file; `is_last` when none come after them.
    pub fn push(&mut self, bytes: &[u8], is_last: bool) {
        let mut rest = std::mem::take(&mut self.rest);
        rest.extend_from_slice(bytes);
        let mut at = 0;
        while rest.len() - at > 2 * BLOCK || (is_last && at < rest.len()) {
            let length = cut(&rest[at..], self.charset);
            let block = &rest[at..at + length];
            at += length;
            if self.blocks.is_empty() && self.end.before == Size::default() {
                self.prints[0] = print(block);
            }
            if is_last && at == rest.len() {
                self.prints[1] = print(block);
            }
            self.take(block);
        }
        rest.drain(..at);
        self.rest = rest;
        self.is_done = is_last;
    }

    fn take(&mut self, bytes: &[u8]) {
        self.guess(bytes);
        let found = measure(bytes, self.charset);
        self.blocks.push(self.end);
        self.end.raw += bytes.len() as u64;
        self.end.before += found.size;
        for (sum, count) in self.endings.iter_mut().zip(found.endings) {
            *sum += count;
        }
        self.is_lossy |= found.is_lossy;
    }

    /// A file that was plain ASCII so far can still turn out to be in any
    /// encoding that contains it.
    fn guess(&mut self, bytes: &[u8]) {
        let was_ascii = self.end.before.bytes == self.end.before.chars;
        if self.is_sure || !was_ascii || bytes.is_ascii() {
            return;
        }
        self.is_sure = true;
        if self.charset == Charset::UTF8 && std::str::from_utf8(bytes).is_err() {
            self.charset = encoding::guess(bytes, Charset::UTF8);
        }
    }

    pub fn size(&self) -> Size {
        self.end.before
    }

    pub fn is_done(&self) -> bool {
        self.is_done
    }

    pub fn charset(&self) -> Charset {
        self.charset
    }

    /// The most common line end, and whether there are others.
    pub fn ending(&self) -> (LineEnding, bool) {
        encoding::common_ending(self.endings)
    }

    fn without_blocks(&self) -> Index {
        Index {
            blocks: Vec::new(),
            rest: self.rest.clone(),
            ..*self
        }
    }

    fn block_at(&self, is_before: impl Fn(&Block) -> bool) -> usize {
        self.blocks.partition_point(is_before).saturating_sub(1)
    }

    fn next(&self, block: usize) -> Block {
        self.blocks.get(block + 1).copied().unwrap_or(self.end)
    }
}

fn print(bytes: &[u8]) -> u64 {
    let mut hasher = DefaultHasher::new();
    hasher.write(bytes);
    hasher.finish()
}

/// How many of these bytes make a block: no letter and no line end is cut.
fn cut(bytes: &[u8], charset: Charset) -> usize {
    if bytes.len() <= BLOCK + BLOCK / 2 {
        return bytes.len();
    }
    let is_whole = |at: usize| match charset {
        Charset::Utf32Le | Charset::Utf32Be => at.is_multiple_of(4),
        Charset::Web(encoding) if encoding == encoding_rs::UTF_16LE => {
            at.is_multiple_of(2) && !(0xDC..0xE0).contains(&bytes[at + 1])
        }
        Charset::Web(encoding) if encoding == encoding_rs::UTF_16BE => {
            at.is_multiple_of(2) && !(0xDC..0xE0).contains(&bytes[at])
        }
        Charset::Web(encoding) if encoding == encoding_rs::UTF_8 => {
            !(0x80..0xC0).contains(&bytes[at])
        }
        Charset::Web(encoding) if encoding.is_single_byte() => true,
        // Nothing below "0" is the second half of a letter in any of them.
        Charset::Web(_) => bytes[at - 1] < b'0',
    };
    // A block that begins with a line feed may have left its return behind.
    let unit = charset.unit();
    let splits_ending = |at: usize| {
        at >= unit
            && encoding::is_unit(&bytes[at - unit..], charset, '\r')
            && encoding::is_unit(&bytes[at..], charset, '\n')
    };
    (BLOCK / 2..=BLOCK)
        .rev()
        .find(|at| is_whole(*at) && !splits_ending(*at))
        .unwrap_or(BLOCK / 4 * 4)
}

struct Measured {
    size: Size,
    endings: [u64; 3],
    is_lossy: bool,
}

fn measure(bytes: &[u8], charset: Charset) -> Measured {
    let decoded;
    let (text, is_lossy) = match std::str::from_utf8(bytes) {
        Ok(text) if charset == Charset::UTF8 => (text, false),
        _ => {
            decoded = encoding::text_of(bytes, charset);
            (&*decoded.0, decoded.1)
        }
    };
    let whole = Size::of(text);
    let raw = text.as_bytes();
    let (mut pairs, mut returns) = (0, 0);
    for at in memchr::memchr_iter(b'\r', raw) {
        if raw.get(at + 1) == Some(&b'\n') {
            pairs += 1;
        } else {
            returns += 1;
        }
    }
    Measured {
        // Every line end is one character in the editor.
        size: Size {
            bytes: whole.bytes - pairs,
            lines: whole.lines + returns,
            chars: whole.chars - pairs,
        },
        endings: [whole.lines - pairs, pairs, returns],
        is_lossy,
    }
}

/// A file as the text it holds.
pub struct Original {
    file: File,
    pub stamp: Stamp,
    /// The byte order mark was there.
    pub mark: bool,
    index: RwLock<Index>,
    /// Held by the one that looks through the file: two at once would count
    /// the same part twice.
    looking: Mutex<()>,
    cache: Mutex<Vec<(usize, Arc<str>)>>,
    /// A part couldn't be read, or is not what it was.
    is_broken: AtomicBool,
}

impl std::fmt::Debug for Original {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Original({:?})", self.stamp)
    }
}

impl Original {
    /// Open a file. `charset` is the encoding the user chose. Nothing is
    /// known of it but its beginning, see [`Original::look_on`].
    pub fn open(path: &Path, charset: Option<Charset>, fallback: Charset) -> Result<Original> {
        let file = File::open(path)?;
        let meta = file.metadata()?;
        let stamp = Stamp {
            size: meta.len(),
            modified: meta.modified().ok(),
        };
        let mut start = vec![0; STEP.min(meta.len() as usize)];
        let length = read_at(&file, &mut start, 0)?;
        start.truncate(length);
        let is_whole = length as u64 == meta.len();
        let found = encoding::detect(&start, is_whole, fallback);
        let used = charset.unwrap_or(found.0);
        let mark = found.1 && used == found.0;
        let begins = if mark { used.mark().len() as u64 } else { 0 };
        let is_sure = charset.is_some() || mark || !start.is_ascii();
        let original = Original::with(file, stamp, mark, Index::new(used, is_sure, begins));
        original.look_on(STEP as u64)?;
        Ok(original)
    }

    /// A file whose index is known already: it was made while it was written.
    pub fn written(file: File, stamp: Stamp, mark: bool, index: Index) -> Original {
        Original::with(file, stamp, mark, index)
    }

    fn with(file: File, stamp: Stamp, mark: bool, index: Index) -> Original {
        Original {
            file,
            stamp,
            mark,
            index: RwLock::new(index),
            looking: Mutex::default(),
            cache: Mutex::default(),
            is_broken: AtomicBool::new(false),
        }
    }

    pub fn index(&self) -> RwLockReadGuard<'_, Index> {
        self.index
            .read()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    fn cache(&self) -> MutexGuard<'_, Vec<(usize, Arc<str>)>> {
        self.cache
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn size(&self) -> Size {
        self.index().size()
    }

    pub fn is_broken(&self) -> bool {
        self.is_broken.load(Ordering::Relaxed)
    }

    /// What the file was written like.
    pub fn format(&self) -> Format {
        let index = self.index();
        let (ending, mixed) = index.ending();
        Format {
            charset: index.charset(),
            mark: self.mark,
            ending,
            mixed,
        }
    }

    pub fn is_lossy(&self) -> bool {
        self.index().is_lossy
    }

    /// How much of the file was looked through, from 0 to 1.
    pub fn share(&self) -> f32 {
        let index = self.index();
        if index.is_done() {
            1.
        } else {
            index.end.raw as f32 / self.stamp.size.max(1) as f32
        }
    }

    /// Look through the next `bytes` of the file; `true` when it has ended.
    /// The readers are held up only for the moment the index is put back.
    pub fn look_on(&self, bytes: u64) -> Result<bool> {
        let _looks = self
            .looking
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let mut read = 0;
        while read < bytes {
            let (mut index, from) = {
                let index = self.index();
                if index.is_done() {
                    return Ok(true);
                }
                let from = index.end.raw + index.rest.len() as u64;
                // Only the end of it is looked at; the blocks stay behind.
                (index.without_blocks(), from)
            };
            let left = self.stamp.size.saturating_sub(from).min(STEP as u64);
            let mut buffer = vec![0; left as usize];
            let length = read_at(&self.file, &mut buffer, from)?;
            if length as u64 != left {
                // The file was cut short since it was opened.
                self.is_broken.store(true, Ordering::Relaxed);
            }
            index.push(
                &buffer[..length],
                from + length as u64 >= self.stamp.size || length == 0,
            );
            read += left.max(1);
            let mut known = self
                .index
                .write()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let blocks = std::mem::take(&mut known.blocks);
            let new = std::mem::take(&mut index.blocks);
            *known = index;
            known.blocks = blocks;
            known.blocks.extend(new);
        }
        Ok(self.index().is_done())
    }

    /// The bytes of a block as they are in the file.
    fn raw_block(&self, block: usize) -> Result<Vec<u8>> {
        let (start, end) = {
            let index = self.index();
            (index.blocks[block].raw, index.next(block).raw)
        };
        let mut bytes = vec![0; (end - start) as usize];
        let length = read_at(&self.file, &mut bytes, start)?;
        if length != bytes.len() {
            return Err(Error::new(
                ErrorKind::UnexpectedEof,
                "the file is shorter now",
            ));
        }
        Ok(bytes)
    }

    /// The text of a block, with one character for every line end.
    fn read_block(&self, block: usize) -> Result<Arc<str>> {
        let bytes = self.raw_block(block)?;
        let (charset, length) = {
            let index = self.index();
            let length = index.next(block).before.bytes - index.blocks[block].before.bytes;
            (index.charset(), length)
        };
        let text = encoding::normal(encoding::text_of(&bytes, charset).0);
        if text.len() as u64 != length {
            return Err(Error::other("the file was changed meanwhile"));
        }
        Ok(text.into())
    }

    /// The same for what is shown: from the cache, and something of the right
    /// length also when the disk fails, so that no place moves.
    fn block(&self, block: usize) -> Arc<str> {
        let mut cache = self.cache();
        if let Some(at) = cache.iter().position(|(known, _)| *known == block) {
            let found = cache.remove(at);
            let text = found.1.clone();
            cache.push(found);
            return text;
        }
        let text = self.read_block(block).unwrap_or_else(|e| {
            self.is_broken.store(true, Ordering::Relaxed);
            log::warn!("a part of a file can't be read: {e}");
            let index = self.index();
            let length = index.next(block).before.bytes - index.blocks[block].before.bytes;
            "?".repeat(length as usize).into()
        });
        if cache.len() >= KEPT {
            cache.remove(0);
        }
        cache.push((block, text.clone()));
        text
    }

    fn place(&self, offset: u64) -> Option<(usize, Size)> {
        let index = self.index();
        if index.blocks.is_empty() {
            return None;
        }
        let block = index.block_at(|block| block.before.bytes <= offset);
        Some((block, index.blocks[block].before))
    }

    /// How much text is before `offset`, which is the beginning of a letter.
    pub fn size_before(&self, offset: u64) -> Size {
        let size = self.size();
        if offset >= size.bytes {
            return size;
        }
        let Some((block, before)) = self.place(offset) else {
            return Size::default();
        };
        let text = self.block(block);
        let inside = floor(&text, (offset - before.bytes) as usize);
        before + Size::of(&text[..inside])
    }

    /// What a part holds. Places that stand close together are counted from
    /// one to the other.
    pub fn size_of(&self, range: Range<u64>) -> Size {
        if let Some((block, before)) = self.place(range.start) {
            let text = self.block(block);
            let from = (range.start - before.bytes) as usize;
            let to = (range.end - before.bytes) as usize;
            if let Some(part) = text.get(from..to) {
                return Size::of(part);
            }
        }
        self.size_before(range.end) - self.size_before(range.start)
    }

    /// Where the line after `line` line ends begins.
    pub fn line_start(&self, line: u64) -> u64 {
        if line == 0 {
            return 0;
        }
        let (block, before) = {
            let index = self.index();
            if line > index.size().lines || index.blocks.is_empty() {
                return index.size().bytes;
            }
            let block = index.block_at(|block| block.before.lines < line);
            (block, index.blocks[block].before)
        };
        before.bytes + after_line(&self.block(block), line - before.lines) as u64
    }

    /// Where the character after `count` others begins.
    pub fn char_start(&self, count: u64) -> u64 {
        let (block, before) = {
            let index = self.index();
            if count >= index.size().chars || index.blocks.is_empty() {
                return index.size().bytes;
            }
            let block = index.block_at(|block| block.before.chars <= count);
            (block, index.blocks[block].before)
        };
        before.bytes + after_chars(&self.block(block), count - before.chars) as u64
    }

    /// The beginning of the letter `offset` lies in.
    pub fn floor(&self, offset: u64) -> u64 {
        match self.place(offset) {
            Some((block, before)) if offset < self.size().bytes => {
                before.bytes + floor(&self.block(block), (offset - before.bytes) as usize) as u64
            }
            _ => self.size().bytes,
        }
    }

    /// Hand a part of the text over piece by piece, from the cache.
    pub fn show(&self, range: Range<u64>, mut each: impl FnMut(&str)) {
        let mut at = range.start;
        while at < range.end {
            let Some((block, before)) = self.place(at) else {
                return;
            };
            let text = self.block(block);
            let from = (at - before.bytes) as usize;
            let to = ((range.end - before.bytes) as usize).min(text.len());
            if from >= to {
                return;
            }
            each(&text[from..to]);
            at = before.bytes + to as u64;
        }
    }

    /// The same for work in the background: past the cache, and a failure
    /// ends it.
    pub fn stream(
        &self,
        range: Range<u64>,
        mut each: impl FnMut(&str) -> Result<()>,
    ) -> Result<()> {
        let mut at = range.start;
        while at < range.end {
            let Some((block, before)) = self.place(at) else {
                return Ok(());
            };
            let text = self.read_block(block)?;
            let from = (at - before.bytes) as usize;
            let to = ((range.end - before.bytes) as usize).min(text.len());
            each(&text[from..to])?;
            at = before.bytes + to as u64;
        }
        Ok(())
    }

    /// The bytes of a part of the text just as they are in the file.
    pub fn copy(&self, range: Range<u64>, mut each: impl FnMut(&[u8]) -> Result<()>) -> Result<()> {
        let charset = self.index().charset();
        let mut at = range.start;
        while at < range.end {
            let Some((block, before)) = self.place(at) else {
                return Ok(());
            };
            let end = {
                let index = self.index();
                index.next(block).before.bytes
            };
            let bytes = self.raw_block(block)?;
            let from = encoding::raw_offset(&bytes, charset, (at - before.bytes) as usize);
            let to = if range.end >= end {
                bytes.len()
            } else {
                encoding::raw_offset(&bytes, charset, (range.end - before.bytes) as usize)
            };
            each(&bytes[from..to])?;
            at = end;
        }
        Ok(())
    }

    /// The file has grown at its end: look at what was added. `false` when
    /// something else has changed too, and it has to be read anew.
    pub fn grown(&self, path: &Path) -> Result<Option<Original>> {
        let file = File::open(path)?;
        let meta = file.metadata()?;
        let mut index = self.index().clone();
        if !index.is_done || index.is_lossy || meta.len() < self.stamp.size {
            return Ok(None);
        }
        let Some(last) = index.blocks.pop() else {
            return Ok(None);
        };
        // The last block and the first one tell whether the rest is the same.
        let first = index.blocks.first().unwrap_or(&last).raw;
        let second = index.blocks.get(1).unwrap_or(&last).raw;
        let first_end = if index.blocks.is_empty() {
            index.end.raw
        } else {
            second
        };
        let mut bytes = Vec::new();
        for (range, print_before) in [(first..first_end, 0), (last.raw..index.end.raw, 1)] {
            bytes = vec![0; (range.end - range.start) as usize];
            let length = read_at(&file, &mut bytes, range.start)?;
            if length != bytes.len() || print(&bytes) != index.prints[print_before] {
                return Ok(None);
            }
        }
        let found = measure(&bytes, index.charset);
        for (sum, count) in index.endings.iter_mut().zip(found.endings) {
            *sum -= count;
        }
        index.end = last;
        index.is_done = false;
        let stamp = Stamp {
            size: meta.len(),
            modified: meta.modified().ok(),
        };
        Ok(Some(Original::with(file, stamp, self.mark, index)))
    }

    /// Whether the file behind this text is still the one that was opened. It
    /// may have been put aside by another one since, which changes nothing
    /// here.
    pub fn is_same(&self) -> bool {
        self.file.metadata().is_ok_and(|meta| {
            meta.len() == self.stamp.size && meta.modified().ok() == self.stamp.modified
        })
    }
}

/// The last place up to `at` where a letter begins.
pub fn floor(text: &str, at: usize) -> usize {
    let mut at = at.min(text.len());
    while !text.is_char_boundary(at) {
        at -= 1;
    }
    at
}

/// Fill `buffer` from a place of the file; less only at its end.
fn read_at(file: &File, buffer: &mut [u8], from: u64) -> Result<usize> {
    let mut done = 0;
    while done < buffer.len() {
        let place = from + done as u64;
        #[cfg(windows)]
        let read = std::os::windows::fs::FileExt::seek_read(file, &mut buffer[done..], place);
        #[cfg(unix)]
        let read = std::os::unix::fs::FileExt::read_at(file, &mut buffer[done..], place);
        match read {
            Ok(0) => break,
            Ok(count) => done += count,
            Err(e) if e.kind() == ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(done)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;

    /// Lines of every length in several alphabets, some 400 KB.
    fn sample(ending: &str) -> String {
        let mut text = String::new();
        for number in 0..6000 {
            text.push_str(&format!(
                "{number} berth \u{43f}\u{440}\u{438}\u{447}\u{430}\u{43b} "
            ));
            text.push_str(&"\u{439} ".repeat(number % 37));
            text.push_str(ending);
        }
        text.push_str("no end");
        text
    }

    fn opened(folder: &Folder, name: &str, bytes: &[u8]) -> Original {
        let path = folder.0.join(name);
        std::fs::write(&path, bytes).unwrap();
        let original = Original::open(&path, None, Charset::UTF8).unwrap();
        while !original.look_on(1).unwrap() {}
        original
    }

    fn whole(original: &Original) -> String {
        let mut text = String::new();
        original.show(0..original.size().bytes, |part| text.push_str(part));
        text
    }

    #[test]
    fn every_encoding_gives_the_text_the_editor_would_have() {
        let folder = Folder::new("huge-encodings");
        let charsets = [
            "UTF-8",
            "UTF-16LE",
            "UTF-16BE",
            "UTF-32LE",
            "windows-1251",
            "Shift_JIS",
            "GBK",
        ];
        for (number, name) in charsets.iter().enumerate() {
            let format = Format {
                charset: Charset::named(name).unwrap(),
                mark: matches!(number, 0 | 2 | 3),
                ending: LineEnding::ALL[number % 3],
                mixed: false,
            };
            // Two of these alphabets have no Ukrainian letters.
            let text = sample("\n").replace('\u{439}', "\u{438}");
            let bytes = encoding::encode(&text, format).unwrap();
            let path = folder.0.join(name);
            std::fs::write(&path, &bytes).unwrap();
            let chosen = (number > 3).then_some(format.charset);
            let original = Original::open(&path, chosen, Charset::UTF8).unwrap();
            while !original.look_on(100_000).unwrap() {}
            assert!(whole(&original) == text, "{name}");
            assert_eq!(original.size(), Size::of(&text), "{name}");
            let found = original.format();
            assert_eq!(
                (found.charset, found.mark),
                (format.charset, format.mark),
                "{name}"
            );
            assert_eq!(
                (found.ending, found.mixed),
                (format.ending, false),
                "{name}"
            );
            assert!(original.index().blocks.len() > 4, "{name}");
            // The bytes of a part are those of the file.
            let cut = floor(&text, text.len() / 3) as u64;
            let mut copy = Vec::new();
            for range in [0..cut, cut..text.len() as u64] {
                let mut add = |part: &[u8]| {
                    copy.extend_from_slice(part);
                    Ok(())
                };
                original.copy(range, &mut add).unwrap();
            }
            let start = if format.mark {
                format.charset.mark().len()
            } else {
                0
            };
            assert!(copy == bytes[start..], "{name}");
        }
    }

    #[test]
    fn places_are_found_like_in_a_string() {
        let folder = Folder::new("huge-places");
        let text = sample("\n");
        let original = opened(&folder, "a.txt", sample("\r\n").as_bytes());
        for at in [0, 1, 70_000, 131_072, 200_001, text.len()] {
            let at = floor(&text, at);
            let size = Size::of(&text[..at]);
            assert_eq!(original.size_before(at as u64), size);
            assert_eq!(original.char_start(size.chars), at as u64);
            let start = after_line(&text, size.lines) as u64;
            assert_eq!(original.line_start(size.lines), start);
        }
        let lines = Size::of(&text).lines;
        assert_eq!(original.line_start(lines + 5), text.len() as u64);
        let letter = text.find('\u{43f}').unwrap() as u64;
        assert_eq!(original.floor(letter + 1), letter);
        assert_eq!(original.floor(u64::MAX), text.len() as u64);
        let (near, far) = (floor(&text, 60_000), floor(&text, 140_000));
        let part = near as u64..far as u64;
        assert_eq!(original.size_of(part.clone()), Size::of(&text[near..far]));
        let mut streamed = String::new();
        let mut add = |part: &str| {
            streamed.push_str(part);
            Ok(())
        };
        original.stream(part, &mut add).unwrap();
        assert!(streamed == text[near..far]);
    }

    #[test]
    fn a_file_that_turns_out_to_be_in_an_old_encoding_is_read_as_such() {
        let folder = Folder::new("huge-late");
        let old = Charset::named("windows-1251").unwrap();
        let words = "\u{441}\u{443}\u{434}\u{43d}\u{43e} \u{443} \u{43f}\u{440}\u{438}\u{447}\u{430}\u{43b}\u{430}\n";
        let text = "plain line\n".repeat(200_000) + &words.repeat(5000);
        let format = Format {
            charset: old,
            ..Format::default()
        };
        let original = opened(&folder, "a.txt", &encoding::encode(&text, format).unwrap());
        assert_eq!(original.format().charset, old);
        assert!(whole(&original) == text);
        // One broken byte among good letters is no other encoding.
        let mut bytes = words.repeat(9000).into_bytes();
        bytes[100_001] = 0xFF;
        let original = opened(&folder, "b.txt", &bytes);
        assert_eq!(original.format().charset, Charset::UTF8);
        assert!(original.is_lossy());
        let mut copy = Vec::new();
        let size = original.size().bytes;
        for range in [0..100_020, 100_020..size] {
            let range = original.floor(range.start)..original.floor(range.end);
            original
                .copy(range, |part| {
                    copy.extend_from_slice(part);
                    Ok(())
                })
                .unwrap();
        }
        assert!(copy == bytes, "the broken byte stays what it was");
    }

    #[test]
    fn a_log_that_grows_is_not_read_again() {
        let folder = Folder::new("huge-grown");
        let text = sample("\n");
        let original = opened(&folder, "a.log", text.as_bytes());
        let path = folder.0.join("a.log");
        assert!(original.is_same());
        let longer = format!("{text} and more\n{text}");
        std::fs::write(&path, &longer).unwrap();
        let grown = original.grown(&path).unwrap().unwrap();
        assert!(!grown.index().is_done());
        while !grown.look_on(1).unwrap() {}
        assert!(whole(&grown) == longer);
        assert_eq!(grown.size(), Size::of(&longer));
        assert_eq!(grown.format().ending, LineEnding::Lf);
        std::fs::write(&path, longer.replace("5999", "9999")).unwrap();
        assert!(
            original.grown(&path).unwrap().is_none(),
            "the end is another one"
        );
        std::fs::write(&path, "short").unwrap();
        assert!(original.grown(&path).unwrap().is_none());
    }

    #[test]
    fn a_file_that_is_overwritten_breaks_nothing() {
        let folder = Folder::new("huge-overwritten");
        let original = opened(&folder, "a.txt", sample("\n").as_bytes());
        let path = folder.0.join("a.txt");
        std::fs::write(&path, "gone").unwrap();
        let size = original.size().bytes;
        original.cache().clear();
        assert_eq!(whole(&original).len() as u64, size);
        assert!(original.is_broken() && !original.is_same());
        assert!(original.stream(0..size, |_| Ok(())).is_err());
        assert!(original.copy(0..size, |_| Ok(())).is_err());
    }

    #[test]
    fn an_empty_file_has_one_place() {
        let folder = Folder::new("huge-empty");
        let original = opened(&folder, "a.txt", b"");
        assert_eq!(original.size(), Size::default());
        assert_eq!((original.share(), original.floor(9)), (1., 0));
        assert_eq!((original.line_start(0), original.char_start(3)), (0, 0));
        assert_eq!(original.size_before(0), Size::default());
    }
}
