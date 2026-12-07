//! Calendar dates of the search syntax (`before:2026-12-07`): a day in the user's own time
//! zone, turned into the host's exclusive millisecond bounds (specification §8.5).

/// Milliseconds in a day.
const DAY_MS: i64 = 86_400_000;

/// A proleptic Gregorian date.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Date {
    /// The year.
    pub year: i32,
    /// 1–12.
    pub month: u32,
    /// 1–31, within the month.
    pub day: u32,
}

impl Date {
    /// `YYYY-MM-DD`, a real day; `None` otherwise.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.splitn(3, '-');
        let (y, m, d) = (parts.next()?, parts.next()?, parts.next()?);
        if y.len() != 4 || m.len() != 2 || d.len() != 2 {
            return None;
        }
        let date = Self {
            year: y.parse().ok()?,
            month: m.parse().ok()?,
            day: d.parse().ok()?,
        };
        (date.month >= 1 && date.month <= 12 && date.day >= 1 && date.day <= date.month_len())
            .then_some(date)
    }

    fn month_len(self) -> u32 {
        match self.month {
            2 if self.year % 4 == 0 && (self.year % 100 != 0 || self.year % 400 == 0) => 29,
            2 => 28,
            4 | 6 | 9 | 11 => 30,
            _ => 31,
        }
    }

    /// Days since 1970-01-01 (Howard Hinnant's `days_from_civil`).
    #[must_use]
    pub fn days(self) -> i64 {
        let y = i64::from(self.year) - i64::from(self.month <= 2);
        let era = y.div_euclid(400);
        let yoe = y - era * 400;
        let m = i64::from(self.month);
        let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + i64::from(self.day) - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146_097 + doe - 719_468
    }

    /// The day's first millisecond and the next day's, in a zone `utc_offset_minutes` east of
    /// UTC (UTC+2 is 120). A zone whose offset changes within the day (daylight saving) is
    /// better served by the caller's own calendar (`zaun-client`'s JS layer uses `Date`).
    #[must_use]
    pub fn span_ms(self, utc_offset_minutes: i32) -> (i64, i64) {
        let start = self.days() * DAY_MS - i64::from(utc_offset_minutes) * 60_000;
        (start, start + DAY_MS)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_count_days_from_the_epoch_and_reject_impossible_days() {
        assert_eq!(Date::parse("1970-01-01").map(Date::days), Some(0));
        assert_eq!(Date::parse("2000-03-01").map(Date::days), Some(11_017));
        assert_eq!(Date::parse("2024-02-29").map(Date::days), Some(19_782));
        assert_eq!(Date::parse("2023-02-29"), None);
        assert_eq!(Date::parse("2026-13-01"), None);
        assert_eq!(Date::parse("26-12-07"), None);
        assert_eq!(Date::parse("2026-12-7"), None);
    }

    #[test]
    fn a_day_starts_at_local_midnight() {
        let d = Date::parse("2026-12-07").unwrap_or(Date {
            year: 0,
            month: 1,
            day: 1,
        });
        let (utc, _) = d.span_ms(0);
        assert_eq!(utc, 1_796_601_600_000);
        // UTC+2: local midnight is 22:00 UTC the day before.
        assert_eq!(d.span_ms(120), (utc - 7_200_000, utc - 7_200_000 + DAY_MS));
        assert_eq!(d.span_ms(-300).0, utc + 18_000_000);
    }
}
