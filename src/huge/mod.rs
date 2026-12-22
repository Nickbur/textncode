//! Files that are too large for the memory or for the editor of the library
//! (spec 3.1, 3.2 and 3.5). The text stays on the disk: an index tells where
//! its lines are, and what is typed lies beside it in pieces.

pub mod compare;
pub mod document;
pub mod pieces;
pub mod rows;
pub mod save;
pub mod search;
pub mod source;
pub mod steps;
pub mod typing;

use crate::files::disk::{self, Loaded, ReadError, Stamp};
use crate::text::encoding::{self, Charset};
use source::Original;
use std::io::Read as _;
use std::path::Path;
use std::sync::Arc;

/// The library goes through a long line for every letter in it that is not
/// ASCII: typing into a line of 2 MB takes five seconds. With less than this
/// in such lines nobody notices.
const COSTLY: usize = 100 * 1024;

pub enum Opened {
    Whole(Loaded),
    Parts {
        original: Arc<Original>,
        read_only: bool,
    },
}

impl Opened {
    pub fn stamp(&self) -> Stamp {
        match self {
            Opened::Whole(loaded) => loaded.stamp,
            Opened::Parts { original, .. } => original.stamp,
        }
    }
}

/// Open a file the way its size asks for. `charset` is the encoding picked by
/// the user, if any; `anyway` opens what doesn't look like text.
pub fn open(
    path: &Path,
    charset: Option<Charset>,
    fallback: Charset,
    anyway: bool,
) -> Result<Opened, ReadError> {
    let failed = |e: std::io::Error| ReadError::Failed(disk::reason(&e));
    let meta = std::fs::metadata(path).map_err(failed)?;
    if meta.len() <= disk::WHOLE {
        let loaded = disk::read(path, charset, fallback, anyway)?;
        if !is_costly(&loaded.decoded.text) {
            return Ok(Opened::Whole(loaded));
        }
    } else if !anyway && charset.is_none() {
        let mut start = Vec::new();
        std::fs::File::open(path)
            .and_then(|file| file.take(encoding::PROBE as u64).read_to_end(&mut start))
            .map_err(failed)?;
        if encoding::is_binary(&start) {
            return Err(ReadError::NotText(meta.len()));
        }
    }
    Ok(Opened::Parts {
        original: Arc::new(Original::open(path, charset, fallback).map_err(failed)?),
        read_only: meta.permissions().readonly(),
    })
}

fn is_costly(text: &str) -> bool {
    let long = text
        .split('\n')
        .filter(|line| line.len() > disk::LONG_LINE && !line.is_ascii());
    long.map(str::len).sum::<usize>() > COSTLY
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::disk::WHOLE;
    use crate::testing::Folder;

    fn opened(folder: &Folder, name: &str, anyway: bool) -> Result<Opened, ReadError> {
        open(&folder.0.join(name), None, Charset::UTF8, anyway)
    }

    #[test]
    fn the_size_and_the_lines_decide_how_a_file_is_read() {
        let folder = Folder::new("huge-open");
        folder.write("small.txt", "one\ntwo\n");
        folder.write("ascii.json", &"x".repeat(300_000));
        folder.write("letters.json", &"\u{434}".repeat(60_000));
        folder.write(
            "many.txt",
            &format!("{}\n", "\u{434}".repeat(9_000)).repeat(20),
        );
        let large = std::fs::File::create(folder.0.join("large.log")).unwrap();
        std::io::Write::write_all(&mut &large, b"first\n").unwrap();
        for name in ["small.txt", "ascii.json", "many.txt"] {
            let found = opened(&folder, name, false);
            assert!(matches!(found, Ok(Opened::Whole(_))), "{name}");
        }
        let found = opened(&folder, "letters.json", false);
        assert!(matches!(found, Ok(Opened::Parts { .. })));
        // The rest of the file is zeros, which make it no text.
        large.set_len(WHOLE + 1).unwrap();
        let found = opened(&folder, "large.log", false);
        assert!(matches!(found, Err(ReadError::NotText(size)) if size == WHOLE + 1));
        let Ok(Opened::Parts { original, .. }) = opened(&folder, "large.log", true) else {
            panic!("it opens when asked");
        };
        assert_eq!(original.stamp.size, WHOLE + 1);
        assert!(original.share() < 0.1, "only its beginning was read");
        let gone = opened(&folder, "gone.log", false);
        assert!(matches!(gone, Err(ReadError::Failed(_))));
    }

    /// The targets of spec 12:
    /// `cargo test one_gigabyte -- --ignored --nocapture`.
    #[test]
    #[ignore = "it writes 1 GB to the disk and measures times; run by hand (BUILD.md)"]
    fn one_gigabyte_is_there_at_once_and_typed_into() {
        use document::{Document, Edit};
        use std::io::Write as _;
        use std::time::{Duration, Instant};

        const LINE: u64 = 64;
        const LINES: u64 = 1024 * 1024 * 1024 / LINE;
        let row = |number: u64| format!("{number:010} {:52}", "the gauge of berth 4 was read");
        assert_eq!(row(0).len() as u64 + 1, LINE);
        let folder = Folder::new("huge-gigabyte");
        let path = folder.0.join("gauges.log");
        let mut file = std::io::BufWriter::new(std::fs::File::create(&path).unwrap());
        for number in 0..LINES {
            writeln!(file, "{}", row(number)).unwrap();
        }
        drop(file);

        let start = Instant::now();
        let Ok(Opened::Parts { original, .. }) = opened(&folder, "gauges.log", false) else {
            panic!("it is read in parts");
        };
        let mut document = Document::new(original.clone());
        let screen = document.text().read(0..LINE * 60);
        let first = start.elapsed();
        assert!(screen.starts_with(&row(0)) && screen.contains(&row(59)));

        let start = Instant::now();
        while !original.look_on(64 * 1024 * 1024).unwrap() {}
        document.grow();
        let index = start.elapsed();
        assert_eq!(document.text().lines(), LINES + 1);
        let far = document.text().line(12_345_678);
        assert_eq!(document.text().read(far.clone()), row(12_345_678));

        let mut slowest = Duration::ZERO;
        for letter in 0..200 {
            let start = Instant::now();
            document.edit(
                &[Edit::new(far.start + letter..far.start + letter, "x")],
                &[],
                &[],
            );
            let shown = document.text().line(12_345_678 + 40);
            assert_eq!(document.text().read(shown), row(12_345_678 + 40));
            slowest = slowest.max(start.elapsed());
        }
        assert_eq!(document.text().len(), LINES * LINE + 200);
        println!("first screen {first:?}, every line known {index:?}, slowest letter {slowest:?}");
        assert!(first < Duration::from_millis(300), "{first:?}");
        assert!(index < Duration::from_secs(8), "{index:?}");
        assert!(slowest < Duration::from_millis(16), "{slowest:?}");
    }
}
