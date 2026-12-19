use super::Booking;
use anyhow::{Context, Result};
use std::fs::{File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

/// How long a booking may wait in memory.
const FLUSH_EVERY: Duration = Duration::from_millis(500);

/// Appends bookings to the ledger, flushed at most twice a second.
pub struct Store {
    path: PathBuf,
    file: BufWriter<File>,
    pending: usize,
    last_flush: Instant,
}

impl Store {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        let path = path.as_ref().to_owned();
        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .with_context(|| format!("cannot open {}", path.display()))?;
        Ok(Self {
            path,
            file: BufWriter::new(file),
            pending: 0,
            last_flush: Instant::now(),
        })
    }

    pub fn record(&mut self, booking: &Booking) -> Result<()> {
        let line = serde_json::to_string(booking)?;
        self.file.write_all(line.as_bytes())?;
        self.file.write_all(b"\n")?;
        self.pending += 1;
        if self.last_flush.elapsed() >= FLUSH_EVERY {
            self.flush()?;
        }
        Ok(())
    }

    /// Write what is waiting and make sure the disk has it.
    pub fn flush(&mut self) -> Result<()> {
        if self.pending == 0 {
            return Ok(());
        }
        self.file.flush()?;
        self.file.get_ref().sync_data()?;
        self.pending = 0;
        self.last_flush = Instant::now();
        Ok(())
    }

    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for Store {
    fn drop(&mut self) {
        if let Err(error) = self.flush() {
            eprintln!("the last bookings were not written: {error}");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn booking(ship: &str, berth: u16) -> Booking {
        Booking {
            ship: ship.into(),
            berth,
            day: "2026-12-20".into(),
        }
    }

    #[test]
    fn a_booking_is_one_line() {
        let path = std::env::temp_dir().join("one-line.ledger");
        let mut store = Store::open(&path).unwrap();
        store.record(&booking("Albatros", 3)).unwrap();
        store.record(&booking("Nordlys", 5)).unwrap();
        store.flush().unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.lines().count(), 2);
        std::fs::remove_file(path).unwrap();
    }
}
