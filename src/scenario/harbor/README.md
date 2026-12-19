# harbor

Books berths in a small harbour: who arrives when, how deep the water is at
that hour, and which berth is free.

## Run it

```bash
cargo run -- berths --on 2026-12-20
```

The bookings live in one text file, the ledger. Every line is one booking or
one change of it, so the file can be read and repaired by hand.

## Tides

`tide.rs` reads the table of the port office. Times are local, and the night
the clocks change has 25 hours.
