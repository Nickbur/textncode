use super::Booking;
use anyhow::Result;
use std::io::ErrorKind;

/// Read the ledger. A line torn by a crash can only be the last one; it is
/// dropped, and the rest is kept.
pub fn read(path: &str) -> Result<Vec<Booking>> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(error) => return Err(error.into()),
    };
    let whole = text.rfind('\n').map_or(0, |end| end + 1);
    text[..whole]
        .lines()
        .map(|line| Ok(serde_json::from_str(line)?))
        .collect()
}
