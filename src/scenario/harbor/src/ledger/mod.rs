//! The bookings, one line each, in the order they were made.

mod restore;
mod store;

pub use store::Store;

use anyhow::Result;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Booking {
    pub ship: String,
    pub berth: u16,
    pub day: String,
}

pub struct Ledger {
    store: Store,
    bookings: Vec<Booking>,
}

impl Ledger {
    pub fn open(path: &str) -> Result<Ledger> {
        Ok(Ledger {
            bookings: restore::read(path)?,
            store: Store::open(path)?,
        })
    }

    pub fn book(&mut self, booking: Booking) -> Result<()> {
        self.store.record(&booking)?;
        self.bookings.push(booking);
        Ok(())
    }

    pub fn on(&self, day: &str) -> BTreeSet<u16> {
        self.bookings
            .iter()
            .filter(|booking| booking.day == day)
            .map(|booking| booking.berth)
            .collect()
    }
}
