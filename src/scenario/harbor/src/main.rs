mod berth;
mod ledger;
mod tide;

use anyhow::Result;
use ledger::Ledger;

fn main() -> Result<()> {
    let ledger = Ledger::open("bookings.ledger")?;
    let day = std::env::args().nth(2).unwrap_or_else(tide::today);
    for berth in berth::free(&ledger, &day)? {
        println!("{:>3}  {:>4.1} m", berth.number, berth.depth);
    }
    Ok(())
}
