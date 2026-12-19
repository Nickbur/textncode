//! Writing a text that is not in memory (spec 3.4): part by part into a new
//! file beside the old one, which it replaces at the end. What nobody touched
//! is copied as it is.

use super::document::Text;
use super::pieces::From;
use super::source::{Index, Original};
use crate::files::disk::{self, SaveError, Stamp};
use crate::text::encoding::{self, Format};
use std::fs::File;
use std::io::{BufWriter, Error, ErrorKind, Result, Write as _};
use std::path::Path;

/// The writing was stopped by `told`; the old file is still there.
#[derive(Debug)]
pub enum Failure {
    Stopped,
    Save(SaveError),
}

/// The new file with the index that was made on the way.
struct Out {
    file: BufWriter<File>,
    index: Index,
    written: u64,
}

impl Out {
    fn put(&mut self, bytes: &[u8]) -> Result<()> {
        self.file.write_all(bytes)?;
        self.index.push(bytes, false);
        self.written += bytes.len() as u64;
        Ok(())
    }
}

/// Write `text` to `path` in `format`. `told` hears how many bytes of the text
/// are done and says whether to go on. The result is the new file, ready to be
/// read from.
pub fn save(
    text: &Text,
    path: &Path,
    format: Format,
    told: &mut dyn FnMut(u64) -> bool,
) -> std::result::Result<Original, Failure> {
    let original = text.original();
    let had = original.format();
    // Mixed line ends become one kind, as everywhere.
    let is_copied = had.charset == format.charset
        && had.ending == format.ending
        && !had.mixed
        && (!original.is_lossy() || encoding::is_exact(format.charset));
    let mark = if format.mark {
        format.charset.mark()
    } else {
        &[]
    };
    let body = Format {
        mark: false,
        ..format
    };
    let (mut done, mut missing, mut is_stopped) = (0, None, false);
    let mut index = None;
    let written = disk::replace(path, |file| {
        let mut out = Out {
            file: BufWriter::with_capacity(1024 * 1024, file.try_clone()?),
            index: Index::new(format.charset, true, mark.len() as u64),
            written: 0,
        };
        out.file.write_all(mark)?;
        let mut parts = Vec::new();
        text.each(0..text.len(), |from, part| parts.push((from, part)));
        for (from, part) in parts {
            let length = part.end - part.start;
            let mut inside = 0;
            let mut step = |bytes: u64| {
                inside += bytes;
                if told((done + inside).min(done + length)) {
                    Ok(())
                } else {
                    is_stopped = true;
                    Err(Error::from(ErrorKind::Interrupted))
                }
            };
            if from == From::Original && is_copied {
                original.copy(part, |bytes| {
                    out.put(bytes)?;
                    step(bytes.len() as u64)
                })?;
            } else {
                let mut encode = |text: &str| {
                    let bytes = encoding::encode(text, body).map_err(|c| {
                        missing = Some(c);
                        Error::from(ErrorKind::InvalidData)
                    })?;
                    out.put(&bytes)?;
                    step(text.len() as u64)
                };
                match from {
                    From::Original => original.stream(part, &mut encode)?,
                    From::Added => text.added().read(part, &mut encode)?,
                }
            }
            done += length;
        }
        out.index.push(&[], true);
        index = Some(out.index);
        out.file.flush()
    });
    if is_stopped {
        return Err(Failure::Stopped);
    }
    let stamp = match (written, missing) {
        (Err(_), Some(c)) => return Err(Failure::Save(SaveError::Unencodable(c))),
        (Err(e), None) => return Err(Failure::Save(e)),
        (Ok(stamp), _) => stamp,
    };
    reopen(
        path,
        stamp,
        format,
        index.unwrap_or_else(|| unreachable!("it was written")),
    )
    .map_err(|e| Failure::Save(SaveError::Failed(disk::reason(&e))))
}

fn reopen(path: &Path, stamp: Stamp, format: Format, index: Index) -> Result<Original> {
    Ok(Original::written(
        File::open(path)?,
        stamp,
        format.mark,
        index,
    ))
}

#[cfg(test)]
mod tests {
    use super::super::document::tests::{open, sample, whole};
    use super::super::document::{Document, Edit};
    use super::*;
    use crate::testing::Folder;
    use crate::text::encoding::{Charset, LineEnding};
    use std::sync::Arc;

    fn saved(document: &Document, path: &Path, format: Format) -> Original {
        save(document.text(), path, format, &mut |_| true).unwrap_or_else(|e| panic!("{e:?}"))
    }

    fn place(text: &str, at: usize) -> u64 {
        super::super::source::floor(text, at) as u64
    }

    #[test]
    fn what_is_saved_is_what_was_seen_in_every_format() {
        let folder = Folder::new("huge-save");
        let text = sample();
        let mut document = Document::new(open(&folder, &text));
        document.edit(
            &[
                Edit::new(8..8, "new\nlines "),
                Edit::new(place(&text, 40_000)..place(&text, 90_000), ""),
            ],
            &[],
            &[],
        );
        let text = whole(&document);
        for (name, mark, ending) in [
            ("UTF-8", false, LineEnding::Lf),
            ("UTF-8", true, LineEnding::Crlf),
            ("UTF-16LE", true, LineEnding::Lf),
            ("UTF-32BE", false, LineEnding::Cr),
        ] {
            let format = Format {
                charset: Charset::named(name).unwrap(),
                mark,
                ending,
                mixed: false,
            };
            let path = folder.0.join("saved.txt");
            let original = saved(&document, &path, format);
            let bytes = std::fs::read(&path).unwrap();
            assert!(
                bytes == encoding::encode(&text, format).unwrap(),
                "{format:?}"
            );
            assert_eq!(original.format(), format);
            assert_eq!(original.size(), document.text().size());
            assert!(original.is_same());
            let again = Document::new(Arc::new(original));
            assert!(whole(&again) == text, "the index fits the file");
        }
        assert_eq!(
            std::fs::read_dir(&folder.0).unwrap().count(),
            2,
            "nothing is left behind"
        );
    }

    #[test]
    fn a_file_is_saved_over_itself_while_it_is_read() {
        let folder = Folder::new("huge-save-over");
        let text = sample();
        let mut document = Document::new(open(&folder, &text));
        let path = folder.0.join("a.txt");
        let at = place(&text, 70_000);
        for round in 0..3 {
            document.edit(&[Edit::new(at..at, format!("round {round} "))], &[], &[]);
            let format = document.text().original().format();
            let now = document.begin_saving();
            let original = save(&now, &path, format, &mut |_| true).unwrap();
            document.end_saving(Arc::new(original));
            assert!(folder.read("a.txt") == whole(&document));
            assert!(!document.is_dirty() && document.text().as_change().inserted.is_empty());
        }
        while document.undo().is_some() {}
        assert!(whole(&document) == text);
    }

    #[test]
    fn broken_bytes_and_untouched_line_ends_stay_what_they_are() {
        let folder = Folder::new("huge-save-broken");
        let mut bytes = sample().into_bytes();
        bytes[150_000] = 0xFF;
        let path = folder.0.join("b.txt");
        std::fs::write(&path, &bytes).unwrap();
        let original = Original::open(&path, None, Charset::UTF8).unwrap();
        while !original.look_on(1).unwrap() {}
        let mut document = Document::new(Arc::new(original));
        document.edit(&[Edit::new(0..1, "X")], &[], &[]);
        let format = document.text().original().format();
        saved(&document, &path, format);
        bytes[0] = b'X';
        assert!(std::fs::read(&path).unwrap() == bytes);
        // Two kinds of line ends become the usual one.
        std::fs::write(&path, "one\r\ntwo\r\nthree\n").unwrap();
        let original = Original::open(&path, None, Charset::UTF8).unwrap();
        original.look_on(1).unwrap();
        let format = original.format();
        assert!(format.mixed);
        saved(&Document::new(Arc::new(original)), &path, format);
        assert_eq!(folder.read("b.txt"), "one\r\ntwo\r\nthree\r\n");
    }

    #[test]
    fn a_save_that_fails_leaves_the_old_file() {
        let folder = Folder::new("huge-save-fails");
        let text = sample();
        let document = Document::new(open(&folder, &text));
        let path = folder.0.join("a.txt");
        let format = document.text().original().format();
        let mut steps = 0;
        let stopped = save(document.text(), &path, format, &mut |_| {
            steps += 1;
            steps < 3
        });
        assert!(matches!(stopped, Err(Failure::Stopped)));
        let old = Format {
            charset: Charset::named("windows-1252").unwrap(),
            ..format
        };
        let missing = save(document.text(), &path, old, &mut |_| true);
        assert!(matches!(
            missing,
            Err(Failure::Save(SaveError::Unencodable('\u{43f}')))
        ));
        let nowhere = folder.0.join("no-such-folder").join("a.txt");
        let failed = save(document.text(), &nowhere, format, &mut |_| true);
        assert!(matches!(failed, Err(Failure::Save(SaveError::Failed(_)))));
        assert!(folder.read("a.txt") == text);
        assert_eq!(std::fs::read_dir(&folder.0).unwrap().count(), 1);
    }
}
