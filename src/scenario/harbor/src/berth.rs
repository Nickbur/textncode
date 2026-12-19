use crate::ledger::Ledger;
use crate::tide;
use anyhow::Result;

/// A place at the quay.
#[derive(Clone, Debug)]
pub struct Berth {
    pub number: u16,
    /// Water under the keel at the lowest tide of the day, in metres.
    pub depth: f32,
    pub length: f32,
}

const BERTHS: [(u16, f32, f32); 6] = [
    (1, 2.4, 12.0),
    (2, 2.4, 12.0),
    (3, 3.1, 18.0),
    (4, 3.1, 18.0),
    (5, 4.6, 32.0),
    (6, 4.6, 32.0),
];

/// The berths nobody has booked for `day`, the deepest first.
pub fn free(ledger: &Ledger, day: &str) -> Result<Vec<Berth>> {
    let low = tide::lowest(day)?;
    let taken = ledger.on(day);
    let mut free: Vec<Berth> = BERTHS
        .iter()
        .filter(|(number, ..)| !taken.contains(number))
        .map(|(number, depth, length)| Berth {
            number: *number,
            depth: depth + low,
            length: *length,
        })
        .collect();
    free.sort_by(|a, b| b.depth.total_cmp(&a.depth));
    Ok(free)
}
