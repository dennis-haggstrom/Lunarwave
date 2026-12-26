//! Days as people here count them: Swedish time, not UTC. An evening film
//! that ends at half past midnight belongs to the new day, and one that
//! ends at a quarter to one in the summer isn't still "yesterday".

use time::{Date, Duration, Month, OffsetDateTime, Weekday};

/// The last Sunday of a month (March or October, both 31 days long).
fn last_sunday(year: i32, month: Month) -> Date {
    let end = Date::from_calendar_date(year, month, 31).expect("31 days");
    end - Duration::days(match end.weekday() {
        Weekday::Sunday => 0,
        w => w.number_days_from_sunday() as i64,
    })
}

/// What the clock on the wall in Sweden shows at that moment. Summer time
/// runs from 01:00 UTC on the last Sunday of March to that of October.
pub fn swedish(at: OffsetDateTime) -> OffsetDateTime {
    let at = at.to_offset(time::UtcOffset::UTC);
    let turn = |m| last_sunday(at.year(), m).midnight().assume_utc() + Duration::hours(1);
    let summer = at >= turn(Month::March) && at < turn(Month::October);
    at + Duration::hours(if summer { 2 } else { 1 })
}

pub fn today() -> Date {
    swedish(OffsetDateTime::now_utc()).date()
}

/// That many days ago, as "2026-12-26".
pub fn days_ago(days: i64) -> String {
    (today() - Duration::days(days)).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use time::macros::datetime;

    #[test]
    fn follows_the_swedish_clock() {
        let day = |t| swedish(t).date().to_string();
        assert_eq!(day(datetime!(2026-12-25 22:59 UTC)), "2026-12-25");
        assert_eq!(day(datetime!(2026-12-25 23:00 UTC)), "2026-12-26");
        assert_eq!(day(datetime!(2026-07-01 22:00 UTC)), "2026-07-02");
        // Summer time 2026: 29 March to 25 October.
        assert_eq!(swedish(datetime!(2026-03-29 00:59 UTC)).hour(), 1);
        assert_eq!(swedish(datetime!(2026-03-29 01:00 UTC)).hour(), 3);
        assert_eq!(swedish(datetime!(2026-10-25 00:59 UTC)).hour(), 2);
        assert_eq!(swedish(datetime!(2026-10-25 01:00 UTC)).hour(), 2);
    }
}
