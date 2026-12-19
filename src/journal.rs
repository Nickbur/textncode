//! The journal of a tab (spec 3.6): what was changed since its file was saved,
//! written behind what is there already, so that a letter costs the same in a
//! file of any size. A file that was cut off by a crash is read up to the last
//! entry that is whole.

use crate::files::disk::Stamp;
use crate::huge::pieces::{Change, From, Piece, total};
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
        })
    }

    /// Write entries behind the others and wait until they are on the disk.
    pub fn append(&mut self, entries: &[u8]) -> Result<()> {
        self.file.write_all(entries)?;
        self.length += entries.len() as u64;
        self.file.sync_data()
    }

    pub fn is_long(&self) -> bool {
        self.length > LONGEST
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
        assert!(!journal.is_long());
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
