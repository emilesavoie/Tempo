//! The Sunday-evening weekly review.
//!
//! The server checks its clock once a minute. When local time passes Sunday
//! 22:00, the coach is asked to review the week that just ended and the answer
//! is stored as its own saved conversation. If the server was down at 22:00,
//! the review is still written within [`CATCH_UP_HOURS`] afterwards, so a
//! restart does not silently skip a week.
//!
//! All times are the server's local time, which is what the rest of the app
//! already uses for "today". In Docker, set `TZ` if the container runs in UTC.

use chrono::{DateTime, Datelike, Duration, Local, NaiveDate};

/// Local hour at which the review is written.
pub const REVIEW_HOUR: u32 = 22;

/// How long after the boundary a missed review is still created.
pub const CATCH_UP_HOURS: i64 = 24;

/// The Sunday that closes the week to review, when `now` falls inside the
/// review window; `None` at every other time.
pub fn review_date(now: DateTime<Local>) -> Option<NaiveDate> {
    let days_since_sunday = i64::from((now.weekday().num_days_from_monday() + 1) % 7);
    let sunday = now.date_naive() - Duration::days(days_since_sunday);
    let boundary = sunday.and_hms_opt(REVIEW_HOUR, 0, 0)?;
    let local = now.naive_local();

    if local < boundary || local > boundary + Duration::hours(CATCH_UP_HOURS) {
        return None;
    }

    Some(sunday)
}

/// Stable title, used both for the conversation and to avoid writing the same
/// week's review twice.
pub fn title(sunday: NaiveDate) -> String {
    format!("Weekly review · {sunday}")
}

/// What is asked of the coach. The date is explicit so the model does not have
/// to guess which week "last week" means.
pub fn prompt(sunday: NaiveDate) -> String {
    format!(
        "Write my weekly review for the training week ending Sunday, {sunday}. \
         Compare what I completed with what was planned, and cover load, \
         consistency and anything that stood out. Finish with two or three \
         concrete priorities for the coming week. This is a review only: do not \
         propose a workout for the calendar."
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;

    fn at(year: i32, month: u32, day: u32, hour: u32, minute: u32) -> DateTime<Local> {
        Local
            .with_ymd_and_hms(year, month, day, hour, minute, 0)
            .unwrap()
    }

    fn sunday() -> NaiveDate {
        NaiveDate::from_ymd_opt(2026, 12, 6).unwrap()
    }

    #[test]
    fn the_review_window_opens_at_ten_on_sunday() {
        assert_eq!(review_date(at(2026, 12, 6, 21, 59)), None);
        assert_eq!(review_date(at(2026, 12, 6, 22, 0)), Some(sunday()));
    }

    #[test]
    fn monday_morning_still_belongs_to_the_sunday_week() {
        assert_eq!(review_date(at(2026, 12, 7, 9, 0)), Some(sunday()));
    }

    #[test]
    fn a_long_missed_review_is_not_replayed() {
        // Tuesday 00:00 is 26 hours after the boundary.
        assert_eq!(review_date(at(2026, 12, 8, 0, 0)), None);
    }

    #[test]
    fn the_rest_of_the_week_has_no_review_window() {
        // Wednesday 22:00 is the nearest boundary's 3 days later.
        assert_eq!(review_date(at(2026, 12, 9, 22, 0)), None);
        // Sunday morning, before 22:00.
        assert_eq!(review_date(at(2026, 12, 13, 9, 0)), None);
    }

    #[test]
    fn the_title_and_prompt_name_the_reviewed_sunday() {
        assert_eq!(title(sunday()), "Weekly review · 2026-12-06");
        assert_eq!(
            title(sunday()),
            title(NaiveDate::from_ymd_opt(2026, 12, 6).unwrap())
        );
        assert!(prompt(sunday()).contains("2026-12-06"));
    }
}
