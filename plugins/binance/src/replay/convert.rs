//! The archive's CSV rows into quantick's replay rows, a line at a time: a day
//! is never held. Pure but for the streams it is handed.

use std::io::{BufRead, Write};
use std::str::FromStr as _;

use quantick_plugin_protocol::Decimal;

use super::Failure;
use crate::klines::DAY_MS;

/// Rows between two progress reports.
const PROGRESS_ROWS: u64 = 200_000;
/// A stamp this large is in microseconds: as milliseconds it is the year 5138.
/// The archive's spot files changed unit on 2025-01-01.
const MICROSECONDS_FROM: i64 = 100_000_000_000_000;

/// A UTC day, counted from 1970-01-01.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Day(i64);

impl Day {
    pub(super) fn of_ms(ms: i64) -> Self {
        Self(ms.div_euclid(DAY_MS))
    }

    /// Its first millisecond.
    pub(super) fn start_ms(self) -> i64 {
        self.0 * DAY_MS
    }

    pub(super) fn before(self, days: u32) -> Self {
        Self(self.0 - i64::from(days))
    }

    /// Year, month and day of month.
    fn civil(self) -> (i64, i64, i64) {
        let z = self.0 + 719_468;
        let era = z.div_euclid(146_097);
        let of_era = z - era * 146_097;
        let year = (of_era - of_era / 1_460 + of_era / 36_524 - of_era / 146_096) / 365;
        let of_year = of_era - (365 * year + year / 4 - year / 100);
        let march = (5 * of_year + 2) / 153;
        let day = of_year - (153 * march + 2) / 5 + 1;
        let month = if march < 10 { march + 3 } else { march - 9 };
        (year + era * 400 + i64::from(month <= 2), month, day)
    }

    pub(super) fn year(self) -> i64 {
        self.civil().0
    }

    /// `YYYY-MM-DD`.
    pub(super) fn text(self) -> String {
        let (year, month, day) = self.civil();
        format!("{year:04}-{month:02}-{day:02}")
    }

    /// `None` unless `text` is a day that exists, written `YYYY-MM-DD`.
    pub(super) fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split('-').map(|part| part.parse::<i64>().ok());
        let (year, month, day) = (parts.next()??, parts.next()??, parts.next()??);
        if !(1970..=9999).contains(&year) || !(1..=12).contains(&month) {
            return None;
        }
        let year_from_march = year - i64::from(month <= 2);
        let era = year_from_march.div_euclid(400);
        let of_era = year_from_march - era * 400;
        let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
        let days = era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468;
        // Rejects a 30th of February, which comes back as another date.
        Some(Self(days)).filter(|found| found.text() == text)
    }
}

/// Runs `row` over every data line of `input`. The futures files open with a
/// header line and the spot files do not.
fn rows(
    input: &mut dyn BufRead,
    mut row: impl FnMut(&[&str]) -> Result<(), Option<Failure>>,
) -> Result<(), Failure> {
    let mut line = String::new();
    let mut number = 0u64;
    loop {
        line.clear();
        number += 1;
        // A zip reader checks its CRC at the end, and says so as a read error.
        let read = input
            .read_line(&mut line)
            .map_err(|error| Failure::Broken(error.to_string()))?;
        if read == 0 {
            return Ok(());
        }
        let text = line.trim_end();
        if text.is_empty() || (number == 1 && !text.starts_with(|c: char| c.is_ascii_digit())) {
            continue;
        }
        let mut fields = [""; 12];
        let mut width = 0;
        for (slot, field) in fields.iter_mut().zip(text.split(',')) {
            *slot = field;
            width += 1;
        }
        row(&fields[..width])
            .map_err(|failure| failure.unwrap_or(Failure::Broken(format!("line {number}"))))?;
    }
}

/// The epoch milliseconds of a stamp in either unit, inside `day`, as the time
/// of day it is written with.
fn stamp(text: &str, day: Day) -> Option<(i64, String)> {
    let raw: i64 = text.parse().ok()?;
    let ms = if raw >= MICROSECONDS_FROM {
        raw / 1_000
    } else {
        raw
    };
    let of_day = ms - day.start_ms();
    (0..DAY_MS).contains(&of_day).then(|| (ms, clock(of_day)))
}

/// `HH:MM:SS.mmm` of a time into its day.
pub(super) fn clock(of_day_ms: i64) -> String {
    format!(
        "{:02}:{:02}:{:02}.{:03}",
        of_day_ms / 3_600_000,
        of_day_ms / 60_000 % 60,
        of_day_ms / 1_000 % 60,
        of_day_ms % 1_000
    )
}

fn number(text: &str) -> Option<Decimal> {
    Decimal::from_str(text).ok().map(|value| value.normalize())
}

/// Writes the aggTrades of `day` as tape rows and returns its holes, each from
/// the last trade before it to the first after, in epoch milliseconds. The
/// venue's ids are consecutive, so a jump is trades missing. A hole at either
/// end of the day cannot be told from one file.
pub(super) fn trades(
    input: &mut dyn BufRead,
    out: &mut dyn Write,
    day: Day,
    mut progress: impl FnMut(u64),
) -> Result<Vec<(i64, i64)>, Failure> {
    let date = day.text();
    let mut gaps = Vec::new();
    let mut last: Option<(u64, i64)> = None;
    let mut count = 0u64;
    rows(input, |fields| {
        let [id, price, quantity, _, _, time, maker, ..] = fields else {
            return Err(None);
        };
        let id: u64 = id.parse().map_err(|_| None)?;
        let (ms, time) = stamp(time, day).ok_or(None)?;
        let (price, quantity) = number(price).zip(number(quantity)).ok_or(None)?;
        // `maker` is whether the buyer was resting: then the seller crossed.
        let side = if maker.eq_ignore_ascii_case("true") {
            'S'
        } else if maker.eq_ignore_ascii_case("false") {
            'B'
        } else {
            return Err(None);
        };
        if let Some((last_id, last_ms)) = last {
            if id <= last_id || ms < last_ms {
                return Err(Some(Failure::Broken(format!("trade {id} is out of order"))));
            }
            if id > last_id + 1 {
                gaps.push((last_ms, ms));
            }
        }
        last = Some((id, ms));
        writeln!(out, "{date},{time},{price},{quantity},{side},{id}")
            .map_err(|error| Some(Failure::Disk(error)))?;
        count += 1;
        if count.is_multiple_of(PROGRESS_ROWS) {
            progress(count);
        }
        Ok(())
    })?;
    if count == 0 {
        return Err(Failure::Broken("it holds no trade".to_owned()));
    }
    progress(count);
    Ok(gaps)
}

#[cfg(test)]
#[path = "convert_tests.rs"]
mod convert_tests;
