//! The journal of a tab (spec 3.6): what was changed since its file was saved,
//! written behind what is there already, so that a letter costs the same in a
//! file of any size. A file that was cut off by a crash is read up to the last
//! entry that is whole.

use crate::files::disk::Stamp;
use crate::huge::pieces::{Change, From, Measure, Piece, Pieces, total};
use crate::huge::source::Size;
use serde::{Deserialize, Serialize};
use std::fs::File;
use std::io::{Result, Write as _};
use std::ops::Range;
use std::path::Path;
use std::time::{Duration, SystemTime};

const MAGIC: &[u8; 8] = b"txtjrnl1";

/// Past this size the text is written down whole and the journal begins anew.
pub const LONGEST: u64 = 8 * 1024 * 1024;

/// What the changes are counted from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Base {
    pub size: u64,
    /// The time of the file, since 1970.
    modified: Option<Duration>,
}

impl Base {
    /// A text that was written whole beside its journal.
    pub fn of_text(size: u64) -> Base {
        Base {
            size,
            modified: None,
        }
    }

    pub fn of(stamp: Stamp) -> Base {
        let since = |time: SystemTime| time.duration_since(SystemTime::UNIX_EPOCH).ok();
        Base {
            size: stamp.size,
            modified: stamp.modified.and_then(since),
        }
    }
}

/// One entry.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Entry {
    Base(Base),
    /// Text that was typed; the changes after it name parts of it.
    Added(String),
    /// Changes of a text that is read in parts. Of what was removed only the
    /// length is known.
    Changes(Vec<Change>),
    /// A change of a text in memory.
    Replaced(Range<u64>, String),
}

impl Entry {
    /// Put the entry behind others.
    pub fn write(&self, out: &mut Vec<u8>) {
        let mut body = Vec::new();
        match self {
            Entry::Base(base) => {
                body.push(b'b');
                // Two numbers can always be written.
                body.extend(serde_json::to_vec(base).unwrap_or_default());
            }
            Entry::Added(text) => {
                body.push(b'a');
                body.extend_from_slice(text.as_bytes());
            }
            Entry::Changes(changes) => {
                body.push(b'c');
                number(&mut body, changes.len() as u64);
                for change in changes {
                    number(&mut body, change.at);
                    number(&mut body, total(&change.removed).bytes);
                    number(&mut body, change.inserted.len() as u64);
                    for piece in &change.inserted {
                        body.push(u8::from(piece.from == From::Added));
                        for part in [
                            piece.start,
                            piece.size.bytes,
                            piece.size.lines,
                            piece.size.chars,
                        ] {
                            number(&mut body, part);
                        }
                    }
                }
            }
            Entry::Replaced(range, text) => {
                body.push(b'r');
                number(&mut body, range.start);
                number(&mut body, range.end - range.start);
                body.extend_from_slice(text.as_bytes());
            }
        }
        out.extend((body.len() as u32).to_le_bytes());
        out.extend(check(&body).to_le_bytes());
        out.extend(body);
    }

    fn read(body: &[u8]) -> Option<Entry> {
        let (kind, mut rest) = body.split_first()?;
        Some(match kind {
            b'b' => Entry::Base(serde_json::from_slice(rest).ok()?),
            b'a' => Entry::Added(String::from_utf8(rest.to_vec()).ok()?),
            b'c' => {
                let count = take(&mut rest)?;
                let changes = (0..count)
                    .map(|_| read_change(&mut rest))
                    .collect::<Option<_>>()?;
                Entry::Changes(changes)
            }
            b'r' => {
                let start = take(&mut rest)?;
                let length = take(&mut rest)?;
                let text = String::from_utf8(rest.to_vec()).ok()?;
                Entry::Replaced(start..start.checked_add(length)?, text)
            }
            _ => return None,
        })
    }
}

fn read_change(rest: &mut &[u8]) -> Option<Change> {
    let at = take(rest)?;
    let removed = Piece {
        from: From::Original,
        start: 0,
        size: Size {
            bytes: take(rest)?,
            ..Size::default()
        },
    };
    let count = take(rest)?;
    let inserted = (0..count)
        .map(|_| {
            let (from, after) = rest.split_first()?;
            *rest = after;
            Some(Piece {
                from: if *from == 0 {
                    From::Original
                } else {
                    From::Added
                },
                start: take(rest)?,
                size: Size {
                    bytes: take(rest)?,
                    lines: take(rest)?,
                    chars: take(rest)?,
                },
            })
        })
        .collect::<Option<_>>()?;
    Some(Change {
        at,
        removed: vec![removed],
        inserted,
    })
}

/// A number takes a byte for every seven bits it has.
fn number(out: &mut Vec<u8>, mut value: u64) {
    while value >= 0x80 {
        out.push(value as u8 | 0x80);
        value >>= 7;
    }
    out.push(value as u8);
}

fn take(rest: &mut &[u8]) -> Option<u64> {
    let mut value = 0;
    for shift in (0..64).step_by(7) {
        let (byte, after) = rest.split_first()?;
        *rest = after;
        value |= u64::from(byte & 0x7F) << shift;
        if byte & 0x80 == 0 {
            return Some(value);
        }
    }
    None
}

/// FNV-1a: enough to tell an entry that was half written.
fn check(bytes: &[u8]) -> u32 {
    bytes.iter().fold(0x811C_9DC5, |sum, byte| {
        (sum ^ u32::from(*byte)).wrapping_mul(0x0100_0193)
    })
}

/// A journal that is written to.
#[derive(Debug)]
pub struct Journal {
    file: File,
    length: u64,
    /// A write failed: part of an entry may be in the file, and what came
    /// behind it would never be read.
    is_broken: bool,
}

impl Journal {
    /// Begin one; an old one of the same name is gone then.
    pub fn create(path: &Path, base: Base) -> Result<Journal> {
        let mut file = File::create(path)?;
        let mut start = MAGIC.to_vec();
        Entry::Base(base).write(&mut start);
        file.write_all(&start)?;
        Ok(Journal {
            file,
            length: start.len() as u64,
            is_broken: false,
        })
    }

    /// Write entries behind the others and wait until they are on the disk.
    pub fn append(&mut self, entries: &[u8]) -> Result<()> {
        let written = self
            .file
            .write_all(entries)
            .and_then(|()| self.file.sync_data());
        self.length += entries.len() as u64;
        self.is_broken |= written.is_err();
        written
    }

    /// The text has to be written whole and the journal begun anew: it is
    /// long, or a write failed.
    pub fn needs_new(&self) -> bool {
        self.is_broken || self.length > LONGEST
    }
}

/// The entries of a journal, the base first. `None` when the file is none.
pub fn read(path: &Path) -> Result<Option<(Base, Vec<Entry>)>> {
    let bytes = std::fs::read(path)?;
    let Some(mut rest) = bytes.strip_prefix(MAGIC) else {
        return Ok(None);
    };
    let mut entries = Vec::new();
    while let Some((head, after)) = rest.split_first_chunk::<8>() {
        let [a, b, c, d, sum @ ..] = *head;
        let length = u32::from_le_bytes([a, b, c, d]) as usize;
        let Some(body) = after.get(..length) else {
            break;
        };
        if check(body) != u32::from_le_bytes(sum) {
            break;
        }
        let Some(entry) = Entry::read(body) else {
            break;
        };
        entries.push(entry);
        rest = &after[length..];
    }
    Ok(match entries.first() {
        Some(Entry::Base(base)) => Some((*base, entries.split_off(1))),
        _ => None,
    })
}

/// A text in memory after the changes of its journal.
pub fn replayed(mut text: String, entries: &[Entry]) -> String {
    for entry in entries {
        if let Entry::Replaced(range, new) = entry {
            let range = range.start as usize..range.end as usize;
            if text.get(range.clone()).is_none() {
                log::warn!("the journal of a tab doesn't fit its text");
                break;
            }
            text.replace_range(range, new);
        }
    }
    text
}

/// What was typed into a large text and is still in it, in the order of the
/// text, out of its journal: all that is left when its file became another
/// one. Parts with text of the file between them are on lines of their own,
/// as in `Document::typed`.
pub fn typed(base: Base, entries: &[Entry]) -> String {
    let added: String = entries
        .iter()
        .filter_map(|entry| match entry {
            Entry::Added(text) => Some(text.as_str()),
            _ => None,
        })
        .collect();
    let mut pieces = Pieces::default();
    pieces.push(Piece {
        from: From::Original,
        start: 0,
        size: Size {
            bytes: base.size,
            ..Size::default()
        },
    });
    for entry in entries {
        if let Entry::Changes(changes) = entry {
            pieces.apply(changes, &Bytes(&added));
        }
    }
    let (mut typed, mut apart) = (String::new(), false);
    pieces.each(0..pieces.size().bytes, |piece, inside| {
        let range = piece.start + inside.start..piece.start + inside.end;
        let part = added
            .as_bytes()
            .get(range.start as usize..range.end as usize);
        match (piece.from, part) {
            (From::Original, _) => apart = true,
            (From::Added, Some(part)) => {
                if apart && !typed.is_empty() && !typed.ends_with('\n') {
                    typed.push('\n');
                }
                apart = false;
                typed.push_str(&String::from_utf8_lossy(part));
            }
            (From::Added, None) => {}
        }
    });
    typed
}

/// The places of a journal are bytes, and that is all a replay without the
/// file needs.
struct Bytes<'a>(&'a str);

impl Measure for Bytes<'_> {
    fn size_of(&self, from: From, range: Range<u64>) -> Size {
        let bytes = Size {
            bytes: range.end - range.start,
            ..Size::default()
        };
        let typed = (from == From::Added)
            .then(|| self.0.get(range.start as usize..range.end as usize))
            .flatten();
        typed.map_or(bytes, Size::of)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;

    fn entries() -> Vec<Entry> {
        let piece = |from: From, start: u64| Piece {
            from,
            start,
            size: Size {
                bytes: 300,
                lines: 2,
                chars: 150,
            },
        };
        let removed = Piece {
            size: Size {
                bytes: 1 << 40,
                ..Size::default()
            },
            ..piece(From::Original, 0)
        };
        vec![
            Entry::Added("\u{43f}\u{440}\u{438}\n".into()),
            Entry::Changes(vec![Change {
                at: 5_000_000_000,
                removed: vec![removed],
                inserted: vec![piece(From::Added, 7), piece(From::Original, 1 << 35)],
            }]),
            Entry::Replaced(0..2, "abc".into()),
            Entry::Replaced(3..3, "\u{456}".into()),
        ]
    }

    #[test]
    fn what_was_typed_comes_back_as_it_stands_in_the_text() {
        let added = |range: Range<u64>, text: &str| Piece {
            from: From::Added,
            start: range.start,
            size: Size::of(text),
        };
        let gone = |bytes: u64| Piece {
            from: From::Original,
            start: 0,
            size: Size {
                bytes,
                ..Size::default()
            },
        };
        let change = |at: u64, removed: Vec<Piece>, inserted: Piece| {
            Entry::Changes(vec![Change {
                at,
                removed,
                inserted: vec![inserted],
            }])
        };
        // Written 400 ms apart, as the window does while somebody types.
        let entries = [
            Entry::Added("hel".into()),
            change(5, Vec::new(), added(0..3, "hel")),
            Entry::Added("lo".into()),
            change(8, Vec::new(), added(3..5, "lo")),
            Entry::Added(" far".into()),
            change(22, Vec::new(), added(5..9, " far")),
            // "far" is typed over.
            Entry::Added("x".into()),
            change(23, vec![gone(3)], added(9..10, "x")),
        ];
        assert_eq!(typed(Base::of_text(20), &entries), "hello\n x");
        assert_eq!(typed(Base::of_text(20), &entries[..4]), "hello");
        assert_eq!(typed(Base::of_text(20), &[]), "");
    }

    #[test]
    fn a_journal_that_could_not_be_written_is_begun_anew() {
        let folder = Folder::new("journal-broken");
        let path = folder.0.join("1.log");
        let mut journal = Journal::create(&path, Base::of_text(0)).unwrap();
        assert!(!journal.needs_new());
        // A handle that only reads stands in for a full disk.
        journal.file = File::open(&path).unwrap();
        assert!(journal.append(b"half an entry").is_err());
        assert!(journal.needs_new());
    }

    #[test]
    fn what_is_written_is_read_again() {
        let folder = Folder::new("journal");
        let path = folder.0.join("1.log");
        let base = Base::of(Stamp {
            size: 77,
            modified: Some(SystemTime::now()),
        });
        let mut journal = Journal::create(&path, base).unwrap();
        for entry in entries() {
            let mut bytes = Vec::new();
            entry.write(&mut bytes);
            journal.append(&bytes).unwrap();
        }
        assert!(!journal.needs_new());
        assert_eq!(read(&path).unwrap(), Some((base, entries())));
        assert_eq!(replayed("xy.".into(), &entries()), "abc\u{456}.");
        assert_eq!(replayed("x".into(), &entries()), "x", "it doesn't fit");
    }

    #[test]
    fn a_journal_that_was_cut_off_is_read_up_to_there() {
        let folder = Folder::new("journal-cut");
        let path = folder.0.join("1.log");
        let mut journal = Journal::create(&path, Base::default()).unwrap();
        let mut bytes = Vec::new();
        entries().iter().for_each(|entry| entry.write(&mut bytes));
        journal.append(&bytes).unwrap();
        let whole = std::fs::read(&path).unwrap();
        let mut counts = Vec::new();
        for length in 0..whole.len() {
            std::fs::write(&path, &whole[..length]).unwrap();
            counts.push(read(&path).unwrap().map_or(0, |(_, entries)| entries.len()));
        }
        assert!(counts.is_sorted() && counts.last() == Some(&3));
        let mut broken = whole.clone();
        let last = broken.len() - 1;
        broken[last] ^= 1;
        std::fs::write(&path, broken).unwrap();
        assert_eq!(read(&path).unwrap().unwrap().1.len(), 3);
        std::fs::write(&path, "something else").unwrap();
        assert_eq!(read(&path).unwrap(), None);
        let mut none: &[u8] = &[0xFF; 12];
        assert_eq!(take(&mut none), None);
        for body in [&b""[..], b"?", b"c\x05", b"a\xFF", b"r"] {
            assert_eq!(Entry::read(body), None);
        }
    }
}
