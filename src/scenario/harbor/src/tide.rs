use anyhow::{Context, Result};
use jiff::civil::Date;

/// The table of the port office: date, time, height above chart datum.
const TABLE: &str = include_str!("../tides.csv");

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tide {
    pub minutes: u16,
    pub height: f32,
}

pub fn today() -> String {
    jiff::Zoned::now().date().to_string()
}

/// The tides of one day, in the order of the table.
pub fn of(day: &str) -> Result<Vec<Tide>> {
    let day: Date = day.parse().context("the day is written 2026-12-20")?;
    TABLE
        .lines()
        .filter(|line| line.starts_with(&day.to_string()))
        .map(parse)
        .collect()
}

pub fn lowest(day: &str) -> Result<f32> {
    of(day)?
        .iter()
        .map(|tide| tide.height)
        .reduce(f32::min)
        .context("the table ends before this day")
}

fn parse(line: &str) -> Result<Tide> {
    let mut fields = line.split(',').skip(1);
    let time = fields.next().context("no time")?;
    let height = fields.next().context("no height")?;
    let (hours, minutes) = time.split_once(':').context("a time has a colon")?;
    Ok(Tide {
        minutes: hours.parse::<u16>()? * 60 + minutes.parse::<u16>()?,
        height: height.trim().parse()?,
    })
}
