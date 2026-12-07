//! Gemini quota tracking: how many requests Tempo has sent, and when a 429
//! says the exhausted quota resets.
//!
//! The Gemini API has no "remaining quota" endpoint, so the usage numbers here
//! are only what this app has measured. The limit itself and the reset time
//! come from Google's 429 reply: a `QuotaFailure` detail names the exhausted
//! quota (requests per minute or per day, and its value) and a `RetryInfo`
//! detail (or a `Retry-After` header) says how long to wait.

use std::collections::VecDeque;
use std::sync::Mutex;

use chrono::{DateTime, Datelike, Duration as ChronoDuration, NaiveDate, TimeZone, Utc, Weekday};
use serde::Serialize;
use serde_json::Value;

/// How long a measurement window lasts.
const MINUTE_SECS: i64 = 60;
const DAY_SECS: i64 = 24 * 60 * 60;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Scope {
    Minute,
    Day,
}

impl Scope {
    fn as_str(self) -> &'static str {
        match self {
            Scope::Minute => "minute",
            Scope::Day => "day",
        }
    }
}

/// The quota-relevant facts of one 429 reply.
#[derive(Debug, Default, Clone)]
struct QuotaDetails {
    /// Which quota ran out, when its name says so.
    scope: Option<Scope>,
    /// Google's own name for it, e.g.
    /// `GenerateRequestsPerMinutePerProjectPerModel-FreeTier`.
    quota_id: Option<String>,
    /// The quota's value, e.g. 15 requests per minute.
    limit: Option<u32>,
    /// Whether that quota counts requests (token quotas are not request limits).
    counts_requests: bool,
    /// Seconds Google asks us to wait before retrying.
    retry_after_secs: Option<u64>,
}

/// Reads a 429 body (and the `Retry-After` header, as a fallback).
fn parse_quota_details(body: &str, retry_after_header: Option<u64>) -> QuotaDetails {
    let mut details = QuotaDetails {
        retry_after_secs: retry_after_header,
        ..QuotaDetails::default()
    };

    let Ok(value) = serde_json::from_str::<Value>(body) else {
        return details;
    };
    let Some(items) = value.pointer("/error/details").and_then(Value::as_array) else {
        return details;
    };

    for item in items {
        let kind = item.get("@type").and_then(Value::as_str).unwrap_or("");

        if kind.ends_with("RetryInfo") {
            if let Some(seconds) = item
                .get("retryDelay")
                .and_then(Value::as_str)
                .and_then(parse_duration)
            {
                details.retry_after_secs = Some(seconds);
            }
        }

        if kind.ends_with("QuotaFailure") {
            let Some(violation) = item
                .get("violations")
                .and_then(Value::as_array)
                .and_then(|violations| violations.first())
            else {
                continue;
            };

            let quota_id = violation.get("quotaId").and_then(Value::as_str);
            let metric = violation
                .get("quotaMetric")
                .and_then(Value::as_str)
                .unwrap_or("");
            let name = format!("{} {metric}", quota_id.unwrap_or("")).to_lowercase();

            details.scope = if name.contains("perminute") || name.contains("per_minute") {
                Some(Scope::Minute)
            } else if name.contains("perday") || name.contains("per_day") {
                Some(Scope::Day)
            } else {
                None
            };
            details.counts_requests = name.contains("requests");
            details.limit = violation.get("quotaValue").and_then(quota_value);
            if let Some(quota_id) = quota_id {
                details.quota_id = Some(quota_id.to_string());
            }
        }
    }

    details
}

/// `quotaValue` arrives as a string (`"15"`), but accept a number too.
fn quota_value(value: &Value) -> Option<u32> {
    match value {
        Value::String(text) => text.trim().parse().ok(),
        Value::Number(number) => number.as_u64().map(|n| n as u32),
        _ => None,
    }
}

/// A protobuf duration such as `"37s"` or `"1.5s"`, rounded up to whole seconds.
fn parse_duration(raw: &str) -> Option<u64> {
    let seconds: f64 = raw.trim().trim_end_matches('s').parse().ok()?;
    if !seconds.is_finite() || seconds < 0.0 {
        return None;
    }
    Some(seconds.ceil().max(1.0) as u64)
}

/// Where the daily quota comes back: Google resets it at midnight Pacific Time.
/// Without a timezone database, follow the US daylight-saving rules instead.
fn next_pacific_midnight(now: DateTime<Utc>) -> DateTime<Utc> {
    let today_pt = (now - ChronoDuration::hours(8)).date_naive();
    let tomorrow = today_pt + ChronoDuration::days(1);

    let dst_start = nth_weekday(tomorrow.year(), 3, Weekday::Sun, 2);
    let dst_end = nth_weekday(tomorrow.year(), 11, Weekday::Sun, 1);
    // Midnight on the spring-forward day is still PST, and midnight on the
    // fall-back day is still PDT, so those dates keep the earlier offset.
    let offset = if tomorrow == dst_start {
        8
    } else if tomorrow == dst_end || is_pacific_dst(tomorrow) {
        7
    } else {
        8
    };

    let midnight =
        tomorrow.and_hms_opt(0, 0, 0).expect("a valid midnight") + ChronoDuration::hours(offset);
    Utc.from_utc_datetime(&midnight)
}

fn is_pacific_dst(date: NaiveDate) -> bool {
    let start = nth_weekday(date.year(), 3, Weekday::Sun, 2);
    let end = nth_weekday(date.year(), 11, Weekday::Sun, 1);
    date >= start && date < end
}

fn nth_weekday(year: i32, month: u32, weekday: Weekday, n: u32) -> NaiveDate {
    let first = NaiveDate::from_ymd_opt(year, month, 1).expect("valid year and month");
    let delta = (weekday.num_days_from_sunday() + 7 - first.weekday().num_days_from_sunday()) % 7;
    first + ChronoDuration::days(delta as i64 + 7 * (n as i64 - 1))
}

/// How a wait reads: `42s`, `4m 12s`, `6h 03m`, `2d 4h`.
fn humanize(window: ChronoDuration) -> String {
    let seconds = window.num_seconds().max(1);
    if seconds < 60 {
        format!("{seconds}s")
    } else if seconds < 3_600 {
        format!("{}m {:02}s", seconds / 60, seconds % 60)
    } else if seconds < DAY_SECS {
        format!("{}h {:02}m", seconds / 3_600, (seconds % 3_600) / 60)
    } else {
        format!("{}d {}h", seconds / DAY_SECS, (seconds % DAY_SECS) / 3_600)
    }
}

#[derive(Default)]
struct Inner {
    /// Request times within the last 24 hours.
    requests: VecDeque<DateTime<Utc>>,
    last_used_at: Option<DateTime<Utc>>,
    limited_until: Option<DateTime<Utc>>,
    limit_scope: Option<Scope>,
    minute_limit: Option<u32>,
    day_limit: Option<u32>,
    quota_id: Option<String>,
    last_error: Option<String>,
}

/// Shared by every chat request and the weekly review, so the numbers cover all
/// the calls this app makes to Gemini.
pub struct QuotaTracker {
    model: String,
    configured: bool,
    inner: Mutex<Inner>,
}

/// What the chat header draws.
#[derive(Debug, Serialize)]
pub struct QuotaSnapshot {
    pub configured: bool,
    pub model: String,
    pub requests_last_minute: usize,
    pub requests_last_24h: usize,
    /// Google's own limit value, once a 429 has named one.
    pub minute_limit: Option<u32>,
    pub day_limit: Option<u32>,
    /// `"minute"` or `"day"`, and only while the block is still in effect.
    pub limit_scope: Option<&'static str>,
    pub limited_until: Option<DateTime<Utc>>,
    pub last_used_at: Option<DateTime<Utc>>,
    /// The raw 429 body, truncated, for diagnosing an unexpected limit.
    pub last_error: Option<String>,
}

impl QuotaTracker {
    pub fn new(model: String, configured: bool) -> Self {
        Self {
            model,
            configured,
            inner: Mutex::new(Inner::default()),
        }
    }

    fn inner(&self) -> std::sync::MutexGuard<'_, Inner> {
        // A panic while holding the lock would only lose usage counters; never
        // let that break the chat.
        self.inner
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    /// Called once for every request sent to Gemini, retries included.
    pub fn record_request(&self) {
        let now = Utc::now();
        let mut inner = self.inner();
        inner.requests.push_back(now);
        inner.last_used_at = Some(now);
        prune(&mut inner.requests, now);
    }

    /// Records the outcome of a call. Only a 429 changes the quota state.
    pub fn record_response(&self, status: u16, retry_after: Option<u64>, body: &str) {
        if status != 429 {
            return;
        }

        let now = Utc::now();
        let details = parse_quota_details(body, retry_after);
        // A 429 without a readable quota still means "wait a moment".
        let scope = details.scope.unwrap_or(Scope::Minute);
        let reset = match details.retry_after_secs {
            Some(seconds) => now + ChronoDuration::seconds(seconds as i64),
            None if scope == Scope::Day => next_pacific_midnight(now),
            None => now + ChronoDuration::seconds(MINUTE_SECS),
        };

        let mut inner = self.inner();
        inner.limited_until = Some(reset);
        inner.limit_scope = Some(scope);
        if details.counts_requests {
            match scope {
                Scope::Minute => inner.minute_limit = details.limit.or(inner.minute_limit),
                Scope::Day => inner.day_limit = details.limit.or(inner.day_limit),
            }
        }
        if details.quota_id.is_some() {
            inner.quota_id = details.quota_id;
        }
        let mut error = body.chars().take(300).collect::<String>();
        if body.chars().count() > 300 {
            error.push('…');
        }
        inner.last_error = Some(error);
    }

    /// The state the chat header polls.
    pub fn snapshot(&self) -> QuotaSnapshot {
        let now = Utc::now();
        let mut inner = self.inner();
        prune(&mut inner.requests, now);

        let minute_cutoff = now - ChronoDuration::seconds(MINUTE_SECS);
        let day_cutoff = now - ChronoDuration::seconds(DAY_SECS);

        let limited_until = inner.limited_until.filter(|until| *until > now);
        if limited_until.is_none() {
            // The block has expired; stop reporting it as current.
            inner.limited_until = None;
        }

        QuotaSnapshot {
            configured: self.configured,
            model: self.model.clone(),
            requests_last_minute: inner
                .requests
                .iter()
                .filter(|at| **at > minute_cutoff)
                .count(),
            requests_last_24h: inner.requests.iter().filter(|at| **at > day_cutoff).count(),
            minute_limit: inner.minute_limit,
            day_limit: inner.day_limit,
            limit_scope: limited_until.and(inner.limit_scope).map(Scope::as_str),
            limited_until,
            last_used_at: inner.last_used_at,
            last_error: inner.last_error.clone(),
        }
    }

    /// A readable replacement for dumping the raw 429 JSON into the chat.
    pub fn limit_message(retry_after: Option<u64>, body: &str) -> String {
        let details = parse_quota_details(body, retry_after);
        let now = Utc::now();
        let scope = details.scope.unwrap_or(Scope::Minute);

        let tier = if details
            .quota_id
            .as_deref()
            .is_some_and(|id| id.to_lowercase().contains("freetier"))
        {
            " free-tier"
        } else {
            ""
        };
        let limit = details.counts_requests.then_some(details.limit).flatten();
        let what = match (scope, limit) {
            (Scope::Minute, Some(n)) => format!("limit of {n} requests per minute"),
            (Scope::Day, Some(n)) => format!("limit of {n} requests per day"),
            (Scope::Minute, None) => "per-minute quota".to_string(),
            (Scope::Day, None) => "daily quota".to_string(),
        };

        let reset = match details.retry_after_secs {
            Some(seconds) => now + ChronoDuration::seconds(seconds as i64),
            None if scope == Scope::Day => next_pacific_midnight(now),
            None => now + ChronoDuration::seconds(MINUTE_SECS),
        };
        let wait = humanize(reset - now);

        if scope == Scope::Day && details.retry_after_secs.is_none() {
            format!(
                "Gemini's{tier} {what} is used up. It resets at midnight Pacific Time (in {wait})."
            )
        } else {
            let clock = reset.with_timezone(&chrono::Local).format("%-I:%M %p");
            format!("Gemini's{tier} {what} is used up. It resets in {wait} ({clock} local time).")
        }
    }
}

fn prune(requests: &mut VecDeque<DateTime<Utc>>, now: DateTime<Utc>) {
    let cutoff = now - ChronoDuration::seconds(DAY_SECS);
    while requests.front().is_some_and(|at| *at <= cutoff) {
        requests.pop_front();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTE_BODY: &str = r#"{
        "error": {
            "code": 429,
            "message": "You exceeded your current quota, please check your plan and billing details.",
            "status": "RESOURCE_EXHAUSTED",
            "details": [
                {
                    "@type": "type.googleapis.com/google.rpc.QuotaFailure",
                    "violations": [{
                        "quotaMetric": "generativelanguage.googleapis.com/generate_content_free_tier_requests",
                        "quotaId": "GenerateRequestsPerMinutePerProjectPerModel-FreeTier",
                        "quotaDimensions": {"location": "global", "model": "gemini-2.0-flash"},
                        "quotaValue": "15"
                    }]
                },
                {
                    "@type": "type.googleapis.com/google.rpc.RetryInfo",
                    "retryDelay": "37s"
                }
            ]
        }
    }"#;

    const DAY_BODY: &str = r#"{
        "error": {
            "code": 429,
            "status": "RESOURCE_EXHAUSTED",
            "details": [{
                "@type": "type.googleapis.com/google.rpc.QuotaFailure",
                "violations": [{
                    "quotaMetric": "generativelanguage.googleapis.com/generate_content_free_tier_requests",
                    "quotaId": "GenerateRequestsPerDayPerProjectPerModel-FreeTier",
                    "quotaValue": "250"
                }]
            }]
        }
    }"#;

    const TOKEN_BODY: &str = r#"{
        "error": {
            "code": 429,
            "status": "RESOURCE_EXHAUSTED",
            "details": [{
                "@type": "type.googleapis.com/google.rpc.QuotaFailure",
                "violations": [{
                    "quotaMetric": "generativelanguage.googleapis.com/generate_content_free_tier_input_token_count",
                    "quotaId": "GenerateContentInputTokensPerModelPerMinute-FreeTier",
                    "quotaValue": "250000"
                }]
            }]
        }
    }"#;

    #[test]
    fn minute_quota_names_its_limit_and_reset() {
        let details = parse_quota_details(MINUTE_BODY, None);
        assert_eq!(details.scope, Some(Scope::Minute));
        assert_eq!(details.limit, Some(15));
        assert_eq!(details.retry_after_secs, Some(37));
        assert!(details.counts_requests);
        assert!(details.quota_id.unwrap().contains("FreeTier"));
    }

    #[test]
    fn day_quota_is_recognised() {
        let details = parse_quota_details(DAY_BODY, None);
        assert_eq!(details.scope, Some(Scope::Day));
        assert_eq!(details.limit, Some(250));
        assert!(details.counts_requests);
    }

    #[test]
    fn token_quotas_do_not_become_request_limits() {
        let details = parse_quota_details(TOKEN_BODY, None);
        assert_eq!(details.scope, Some(Scope::Minute));
        assert!(!details.counts_requests);
    }

    #[test]
    fn the_retry_after_header_is_a_fallback() {
        let details = parse_quota_details("{}", Some(30));
        assert_eq!(details.scope, None);
        assert_eq!(details.retry_after_secs, Some(30));
    }

    #[test]
    fn an_unreadable_body_does_not_panic() {
        let details = parse_quota_details("<html>429</html>", None);
        assert_eq!(details.scope, None);
        assert!(details.retry_after_secs.is_none());
    }

    #[test]
    fn requests_are_counted_in_the_last_minute_and_day() {
        let tracker = QuotaTracker::new("gemini-test".into(), true);
        assert_eq!(tracker.snapshot().requests_last_minute, 0);

        tracker.record_request();
        tracker.record_request();
        let snapshot = tracker.snapshot();
        assert_eq!(snapshot.requests_last_minute, 2);
        assert_eq!(snapshot.requests_last_24h, 2);
        assert!(snapshot.limited_until.is_none());
    }

    #[test]
    fn a_429_blocks_until_the_reported_reset() {
        let tracker = QuotaTracker::new("gemini-test".into(), true);
        tracker.record_response(429, None, MINUTE_BODY);

        let snapshot = tracker.snapshot();
        assert_eq!(snapshot.minute_limit, Some(15));
        assert_eq!(snapshot.limit_scope, Some("minute"));
        let until = snapshot.limited_until.expect("still limited");
        let remaining = (until - Utc::now()).num_seconds();
        assert!((30..=37).contains(&remaining), "{remaining}s");
    }

    #[test]
    fn a_successful_call_does_not_create_a_limit() {
        let tracker = QuotaTracker::new("gemini-test".into(), true);
        tracker.record_response(200, None, "{}");
        assert!(tracker.snapshot().limited_until.is_none());
    }

    #[test]
    fn the_limit_message_names_the_quota_and_the_wait() {
        let message = QuotaTracker::limit_message(None, MINUTE_BODY);
        assert!(
            message.contains("free-tier limit of 15 requests per minute"),
            "{message}"
        );
        assert!(message.contains("resets in"), "{message}");
        assert!(!message.contains("@type"), "{message}");
    }

    #[test]
    fn the_limit_message_falls_back_to_midnight_pacific() {
        let message = QuotaTracker::limit_message(None, DAY_BODY);
        assert!(message.contains("250 requests per day"), "{message}");
        assert!(message.contains("midnight Pacific Time"), "{message}");
    }

    #[test]
    fn pacific_midnight_follows_daylight_saving() {
        let summer = Utc.with_ymd_and_hms(2026, 7, 4, 12, 0, 0).unwrap();
        assert_eq!(
            next_pacific_midnight(summer).to_rfc3339(),
            "2026-07-05T07:00:00+00:00"
        );

        let winter = Utc.with_ymd_and_hms(2026, 12, 7, 12, 0, 0).unwrap();
        assert_eq!(
            next_pacific_midnight(winter).to_rfc3339(),
            "2026-12-08T08:00:00+00:00"
        );

        // The night before the spring-forward change is still PST.
        let before_spring = Utc.with_ymd_and_hms(2026, 3, 7, 12, 0, 0).unwrap();
        assert_eq!(
            next_pacific_midnight(before_spring).to_rfc3339(),
            "2026-03-08T08:00:00+00:00"
        );

        // The night before the fall-back change is still PDT.
        let before_fall = Utc.with_ymd_and_hms(2026, 10, 31, 12, 0, 0).unwrap();
        assert_eq!(
            next_pacific_midnight(before_fall).to_rfc3339(),
            "2026-11-01T07:00:00+00:00"
        );
    }

    #[test]
    fn waits_read_as_human_durations() {
        assert_eq!(humanize(ChronoDuration::seconds(42)), "42s");
        assert_eq!(humanize(ChronoDuration::seconds(252)), "4m 12s");
        assert_eq!(humanize(ChronoDuration::seconds(21_780)), "6h 03m");
        assert_eq!(humanize(ChronoDuration::seconds(187_200)), "2d 4h");
    }
}
