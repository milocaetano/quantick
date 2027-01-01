//! Deterministic conversion from Cedro `America/Sao_Paulo` (BRT, UTC-3) timestamps to UTC ms.
//!
//! Brazil abolished Daylight Saving Time permanently in 2019 (Decree 9,772/2019), so B3 trading
//! timestamps in BRT have a fixed UTC-3 offset (`+3 hours` to convert local BRT to UTC).

/// Fixed offset to convert `America/Sao_Paulo` (UTC-3) local time to UTC, in milliseconds.
pub const BRT_TO_UTC_OFFSET_MS: i64 = 3 * 3_600_000;

/// Validated Gregorian civil date (`YYYY-MM-DD`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CivilDate {
    pub year: i32,
    pub month: u8,
    pub day: u8,
}

impl CivilDate {
    /// Construct a validated `CivilDate`. Returns `None` if month or day is out of range.
    pub fn new(year: i32, month: u8, day: u8) -> Option<Self> {
        if !(1..=12).contains(&month) {
            return None;
        }
        let max_day = days_in_month(year, month);
        if day == 0 || day > max_day {
            return None;
        }
        Some(Self { year, month, day })
    }

    /// Format as `YYYYMMDD`.
    pub fn to_yyyymmdd(self) -> String {
        format!("{:04}{:02}{:02}", self.year, self.month, self.day)
    }

    /// The date `days` after `1970-01-01`: Howard Hinnant's days-to-civil algorithm.
    pub fn from_days_since_epoch(days: i64) -> Option<Self> {
        let z = days.saturating_add(719_468);
        let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
        let doe = (z - era * 146_097) as u64;
        let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
        let y = (yoe as i64) + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = doy - (153 * mp + 2) / 5 + 1;
        let m = if mp < 10 { mp + 3 } else { mp - 9 };
        let year = (y + if m <= 2 { 1 } else { 0 }) as i32;
        Self::new(year, m as u8, d as u8)
    }

    /// Days since Unix epoch (`1970-01-01`), using Howard Hinnant's civil-to-days algorithm.
    pub fn days_since_epoch(self) -> i64 {
        let y = i64::from(self.year) - if self.month <= 2 { 1 } else { 0 };
        let era = if y >= 0 { y } else { y - 399 } / 400;
        let yoe = y - era * 400; // [0, 399]
        let m = i64::from(self.month);
        let d = i64::from(self.day);
        let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1; // [0, 365]
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy; // [0, 146096]
        era * 146_097 + doe - 719_468
    }
}

fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0)
}

fn days_in_month(year: i32, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

/// Parse an ASCII `YYYYMMDD` date string.
pub fn parse_yyyymmdd(s: &str) -> Option<CivilDate> {
    let trimmed = s.trim();
    if trimmed.len() != 8 || !trimmed.is_ascii() {
        return None;
    }
    let year: i32 = trimmed[0..4].parse().ok()?;
    let month: u8 = trimmed[4..6].parse().ok()?;
    let day: u8 = trimmed[6..8].parse().ok()?;
    CivilDate::new(year, month, day)
}

/// Parse `HHMMSS`, `HHMMSSmmm`, `HHMM`, `HH:MM:SS`, or `HH:MM:SS.mmm` into milliseconds since midnight.
pub fn parse_time_of_day_ms(s: &str) -> Option<i64> {
    let trimmed = s.trim();
    if !trimmed.is_ascii() || trimmed.is_empty() {
        return None;
    }

    if trimmed.contains(':') {
        let mut parts = trimmed.split(':');
        let h: i64 = parts.next()?.parse().ok()?;
        let m: i64 = parts.next()?.parse().ok()?;
        let sec_part = parts.next()?;
        if parts.next().is_some() {
            return None;
        }
        let (sec, ms) = if let Some((s_str, ms_str)) = sec_part.split_once('.') {
            let s_val: i64 = s_str.parse().ok()?;
            let ms_val = parse_fractional_ms(ms_str)?;
            (s_val, ms_val)
        } else {
            (sec_part.parse().ok()?, 0)
        };
        return validate_hms_ms(h, m, sec, ms);
    }

    match trimmed.len() {
        4 => {
            let h: i64 = trimmed[0..2].parse().ok()?;
            let m: i64 = trimmed[2..4].parse().ok()?;
            validate_hms_ms(h, m, 0, 0)
        }
        6 => {
            let h: i64 = trimmed[0..2].parse().ok()?;
            let m: i64 = trimmed[2..4].parse().ok()?;
            let sec: i64 = trimmed[4..6].parse().ok()?;
            validate_hms_ms(h, m, sec, 0)
        }
        9 => {
            let h: i64 = trimmed[0..2].parse().ok()?;
            let m: i64 = trimmed[2..4].parse().ok()?;
            let sec: i64 = trimmed[4..6].parse().ok()?;
            let ms: i64 = trimmed[6..9].parse().ok()?;
            validate_hms_ms(h, m, sec, ms)
        }
        _ => None,
    }
}

fn parse_fractional_ms(frac: &str) -> Option<i64> {
    if frac.is_empty() || !frac.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    match frac.len() {
        1 => Some(frac.parse::<i64>().ok()?.saturating_mul(100)),
        2 => Some(frac.parse::<i64>().ok()?.saturating_mul(10)),
        _ => frac[0..3].parse::<i64>().ok(),
    }
}

fn validate_hms_ms(hour: i64, minute: i64, second: i64, millis: i64) -> Option<i64> {
    if !(0..=23).contains(&hour)
        || !(0..=59).contains(&minute)
        || !(0..=59).contains(&second)
        || !(0..=999).contains(&millis)
    {
        return None;
    }
    let total = hour
        .saturating_mul(3_600_000)
        .saturating_add(minute.saturating_mul(60_000))
        .saturating_add(second.saturating_mul(1_000))
        .saturating_add(millis);
    Some(total)
}

/// Combine a BRT `CivilDate` and BRT time-of-day string into UTC epoch milliseconds.
pub fn brt_date_time_to_utc_ms(date: CivilDate, time_str: &str) -> Option<i64> {
    let time_ms = parse_time_of_day_ms(time_str)?;
    let day_ms = date.days_since_epoch().saturating_mul(86_400_000);
    Some(
        day_ms
            .saturating_add(time_ms)
            .saturating_add(BRT_TO_UTC_OFFSET_MS),
    )
}

/// Parse a `GTC` timestamp (`YYYYMMDDHHMMSS`) in BRT into `(CivilDate, utc_ms)`.
pub fn parse_yyyymmddhhmmss_brt(s: &str) -> Option<(CivilDate, i64)> {
    let trimmed = s.trim();
    if trimmed.len() != 14 || !trimmed.is_ascii() {
        return None;
    }
    let date = parse_yyyymmdd(&trimmed[0..8])?;
    let utc_ms = brt_date_time_to_utc_ms(date, &trimmed[8..14])?;
    Some((date, utc_ms))
}

/// Parse a `GCH` candle timestamp (`YYYYMMDDHHMM` or `YYYYMMDD`) in BRT into UTC milliseconds.
pub fn parse_candle_timestamp_brt(s: &str) -> Option<i64> {
    let trimmed = s.trim();
    if !trimmed.is_ascii() {
        return None;
    }
    match trimmed.len() {
        8 => {
            let date = parse_yyyymmdd(trimmed)?;
            brt_date_time_to_utc_ms(date, "000000")
        }
        12 => {
            let date = parse_yyyymmdd(&trimmed[0..8])?;
            brt_date_time_to_utc_ms(date, &trimmed[8..12])
        }
        14 => {
            let (_, utc_ms) = parse_yyyymmddhhmmss_brt(trimmed)?;
            Some(utc_ms)
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unix_epoch_days_is_zero() {
        let epoch = CivilDate::new(1970, 1, 1).unwrap();
        assert_eq!(epoch.days_since_epoch(), 0);
    }

    #[test]
    fn brt_session_open_converts_to_utc_plus_three_hours() {
        let date = parse_yyyymmdd("20260415").unwrap();
        // 09:00:00.250 BRT -> 12:00:00.250 UTC
        let utc_ms = brt_date_time_to_utc_ms(date, "090000250").unwrap();
        let expected_days = CivilDate::new(2026, 4, 15).unwrap().days_since_epoch();
        let expected = expected_days * 86_400_000 + 12 * 3_600_000 + 250;
        assert_eq!(utc_ms, expected);
    }

    #[test]
    fn brt_late_evening_rolls_over_to_next_utc_day() {
        let date = parse_yyyymmdd("20260415").unwrap();
        // 22:30:00 BRT -> 2026-04-16 01:30:00 UTC
        let utc_ms = brt_date_time_to_utc_ms(date, "223000").unwrap();
        let next_day = CivilDate::new(2026, 4, 16).unwrap().days_since_epoch();
        let expected = next_day * 86_400_000 + 3_600_000 + 30 * 60_000;
        assert_eq!(utc_ms, expected);
    }

    #[test]
    fn parses_gtc_and_candle_timestamps() {
        let (date, gtc_ms) = parse_yyyymmddhhmmss_brt("20260415101530").unwrap();
        assert_eq!(date, CivilDate::new(2026, 4, 15).unwrap());
        assert_eq!(gtc_ms, brt_date_time_to_utc_ms(date, "10:15:30").unwrap());

        let candle_ms = parse_candle_timestamp_brt("202604151015").unwrap();
        assert_eq!(candle_ms, brt_date_time_to_utc_ms(date, "101500").unwrap());
    }

    #[test]
    fn rejects_invalid_dates_and_times_without_panicking() {
        assert!(parse_yyyymmdd("20250229").is_none());
        assert!(parse_yyyymmdd("20240229").is_some());
        assert!(parse_yyyymmdd("bad").is_none());
        assert!(parse_time_of_day_ms("250000").is_none());
        assert!(parse_time_of_day_ms("126000").is_none());
        assert!(parse_time_of_day_ms("non-ascii-é").is_none());
    }
}
