//! Debug builds log to the console. Release builds have no console (Windows)
//! or a detached one, so they log to a file in the data folder that keeps one
//! previous file.

use std::fs::{File, OpenOptions};
use std::io::Write;
use std::path::PathBuf;

/// The log file is rotated once it passes this size.
const ROTATE_BYTES: u64 = 1024 * 1024;

struct RotatingLog {
    path: PathBuf,
    file: Option<File>,
    written: u64,
    limit: u64,
    /// The last line without its time. Windows can fail the same way at every
    /// frame, as long as the screen is locked; once is enough to know it.
    last: Vec<u8>,
}

impl RotatingLog {
    fn open(path: PathBuf, limit: u64) -> std::io::Result<RotatingLog> {
        let file = OpenOptions::new().create(true).append(true).open(&path)?;
        let written = file.metadata()?.len();
        Ok(RotatingLog {
            path,
            file: Some(file),
            written,
            limit,
            last: Vec::new(),
        })
    }

    fn rotate(&mut self) {
        // Close first: Windows cannot rename a file that is still open.
        self.file = None;
        let _ = std::fs::rename(&self.path, self.path.with_extension("log.1"));
        self.file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .ok();
        self.written = 0;
    }
}

impl Write for RotatingLog {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        let time = buf.iter().position(|byte| *byte == b' ');
        let said = &buf[time.unwrap_or_default()..];
        if said == self.last {
            return Ok(buf.len());
        }
        self.last = said.to_vec();
        if self.written >= self.limit {
            self.rotate();
        }
        match &mut self.file {
            Some(file) => {
                let written = file.write(buf)?;
                self.written += written as u64;
                Ok(written)
            }
            // Logging must never take the app down: drop the line instead.
            None => Ok(buf.len()),
        }
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.file.as_mut().map_or(Ok(()), File::flush)
    }
}

pub fn init(data_dir: &std::path::Path) {
    let mut builder = env_logger::Builder::from_env(
        env_logger::Env::default().default_filter_or("warn,textncode=info"),
    );
    if !cfg!(debug_assertions) {
        let path = crate::config::log_path(data_dir);
        match RotatingLog::open(path.clone(), ROTATE_BYTES) {
            Ok(log) => {
                builder.target(env_logger::Target::Pipe(Box::new(log)));
            }
            Err(e) => eprintln!("textncode: cannot open log file {}: {e}", path.display()),
        }
    }
    builder.init();
    // Release builds abort on panic: record why before the process dies.
    let default_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        log::error!("panic: {}", said(info));
        default_hook(info);
    }));
}

/// Where it broke and why. Rust quotes the text a failed cut was made in, and
/// that can be the user's: it stays out.
fn said(info: &std::panic::PanicHookInfo) -> String {
    let words = info.payload_as_str().unwrap_or("no reason given");
    let words = words.split('`').next().unwrap_or_default();
    let words = words.split("; it is inside").next().unwrap_or_default();
    match info.location() {
        Some(place) => format!("{words} ({}:{})", place.file(), place.line()),
        None => words.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::Folder;

    #[test]
    fn a_full_log_moves_aside_and_a_new_one_starts() {
        let folder = Folder::new("log");
        let path = folder.0.join("textncode.log");
        let mut log = RotatingLog::open(path.clone(), 10).unwrap();
        log.write_all(b"first line\n").unwrap();
        log.write_all(b"second\n").unwrap();
        log.flush().unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"second\n");
        assert_eq!(
            std::fs::read(path.with_extension("log.1")).unwrap(),
            b"first line\n"
        );
    }

    #[test]
    fn what_repeats_is_written_once() {
        let folder = Folder::new("log-repeats");
        let path = folder.0.join("textncode.log");
        let mut log = RotatingLog::open(path.clone(), 100).unwrap();
        for line in [
            "[1 ERROR] locked\n",
            "[2 ERROR] locked\n",
            "[3 WARN] other\n",
        ] {
            log.write_all(line.as_bytes()).unwrap();
        }
        let written = std::fs::read_to_string(&path).unwrap();
        assert_eq!(written, "[1 ERROR] locked\n[3 WARN] other\n");
    }

    #[test]
    fn a_log_continues_after_a_restart() {
        let folder = Folder::new("log-again");
        let path = folder.0.join("textncode.log");
        for line in [b"one\n", b"two\n"] {
            RotatingLog::open(path.clone(), 100)
                .unwrap()
                .write_all(line)
                .unwrap();
        }
        assert_eq!(std::fs::read(&path).unwrap(), b"one\ntwo\n");
    }

    #[test]
    fn what_the_user_wrote_stays_out_of_the_log() {
        let heard = std::sync::Arc::new(std::sync::Mutex::new(String::new()));
        let before = std::panic::take_hook();
        std::panic::set_hook(Box::new({
            let heard = heard.clone();
            move |info| *heard.lock().unwrap() = said(info)
        }));
        let secret =
            std::panic::catch_unwind(|| "\u{43f}\u{430}\u{440}\u{43e}\u{43b}\u{44c}"[1..].len());
        std::panic::set_hook(before);
        assert!(secret.is_err());
        let heard = heard.lock().unwrap();
        assert!(heard.contains("logging.rs:"), "{heard}");
        assert!(heard.is_ascii(), "{heard}");
        let path = std::path::Path::new("/home/olena/diary.txt");
        assert_eq!(crate::files::logged(path), "a .txt file");
    }
}
