//! A tiny calendar date type (proleptic Gregorian, UTC) with no clock access,
//! so it works the same on native targets and in WebAssembly.

use std::fmt;

use serde::{Deserialize, Serialize};

const SECS_PER_DAY: i64 = 86_400;

/// A calendar date.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Date {
    /// Year, e.g. 2026.
    pub year: i32,
    /// Month, 1 to 12.
    pub month: u8,
    /// Day of month, 1 to 31.
    pub day: u8,
}

impl Date {
    /// Builds a date, returning `None` when the day does not exist.
    pub fn new(year: i32, month: u8, day: u8) -> Option<Date> {
        if !(1..=12).contains(&month) || day == 0 || day > days_in_month(year, month) {
            return None;
        }
        Some(Date { year, month, day })
    }

    /// The UTC date of a Unix timestamp in seconds.
    pub fn from_unix(secs: i64) -> Date {
        civil_from_days(secs.div_euclid(SECS_PER_DAY))
    }

    /// Unix timestamp of midnight UTC on this date.
    pub fn to_unix(self) -> i64 {
        days_from_civil(self) * SECS_PER_DAY
    }

    /// Parses `YYYY-MM-DD` or `YYYYMMDD`.
    pub fn parse(text: &str) -> Option<Date> {
        let text = text.trim();
        let digits: String = match text.len() {
            10 if text.as_bytes()[4] == b'-' && text.as_bytes()[7] == b'-' => {
                text.chars().filter(|c| *c != '-').collect()
            }
            8 => text.to_owned(),
            _ => return None,
        };
        if digits.len() != 8 || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let year = digits[0..4].parse().ok()?;
        let month = digits[4..6].parse().ok()?;
        let day = digits[6..8].parse().ok()?;
        Date::new(year, month, day)
    }

    /// The date `days` days earlier.
    pub fn minus_days(self, days: i64) -> Date {
        civil_from_days(days_from_civil(self) - days)
    }
}

impl fmt::Display for Date {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

fn is_leap(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn days_in_month(year: i32, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        _ if is_leap(year) => 29,
        _ => 28,
    }
}

// Howard Hinnant's civil calendar algorithms.
fn days_from_civil(date: Date) -> i64 {
    let month = i64::from(date.month);
    let day = i64::from(date.day);
    let year = i64::from(date.year) - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let shifted_month = if month > 2 { month - 3 } else { month + 9 };
    let day_of_year = (153 * shifted_month + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

fn civil_from_days(days: i64) -> Date {
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let shifted_month = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * shifted_month + 2) / 5 + 1;
    let month = if shifted_month < 10 {
        shifted_month + 3
    } else {
        shifted_month - 9
    };
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    Date {
        year: year as i32,
        month: month as u8,
        day: day as u8,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unix_round_trips() {
        let cases = [
            (0, "1970-01-01"),
            (86_399, "1970-01-01"),
            (86_400, "1970-01-02"),
            (951_782_400, "2000-02-29"),
            (1_709_164_800, "2024-02-29"),
            (1_796_947_200, "2026-12-11"),
            (-1, "1969-12-31"),
        ];
        for (secs, text) in cases {
            let date = Date::from_unix(secs);
            assert_eq!(date.to_string(), text, "timestamp {secs}");
            assert_eq!(Date::from_unix(date.to_unix()), date);
        }
    }

    #[test]
    fn parses_both_shapes() {
        assert_eq!(Date::parse("2024-03-09"), Date::new(2024, 3, 9));
        assert_eq!(Date::parse("20240309"), Date::new(2024, 3, 9));
        assert_eq!(Date::parse(" 2024-03-09 "), Date::new(2024, 3, 9));
    }

    #[test]
    fn rejects_bad_dates() {
        for bad in [
            "",
            "2024-3-9",
            "2023-02-29",
            "2024-13-01",
            "2024/03/09",
            "abcdefgh",
            "2024-00-10",
        ] {
            assert_eq!(Date::parse(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn subtracts_days_across_boundaries() {
        let date = Date::new(2024, 3, 1).unwrap();
        assert_eq!(date.minus_days(1), Date::new(2024, 2, 29).unwrap());
        assert_eq!(date.minus_days(366), Date::new(2023, 3, 1).unwrap());
    }

    #[test]
    fn orders_chronologically() {
        assert!(Date::new(2023, 12, 31) < Date::new(2024, 1, 1));
    }
}
