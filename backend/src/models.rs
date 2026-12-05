//! Raw shapes of what intervals.icu returns.
//!
//! Almost everything is `Option` on purpose: the API omits fields you don't
//! log (no HRV strap, no sleep tracker, a manually entered activity...), and
//! a missing field must not make the whole request fail. Unknown fields are
//! ignored by serde, so we only declare what we use.

// Some fields (readiness, sleep score, ...) are parsed now but only used by the
// upcoming readiness rules. Remove this once they are.
#![allow(dead_code)]

use serde::Deserialize;

/// One day of wellness data. `id` is the date as `YYYY-MM-DD`.
#[derive(Debug, Clone, Deserialize)]
pub struct Wellness {
    pub id: String,
    pub ctl: Option<f64>,
    pub atl: Option<f64>,
    #[serde(rename = "rampRate")]
    pub ramp_rate: Option<f64>,
    pub hrv: Option<f64>,
    #[serde(rename = "restingHR")]
    pub resting_hr: Option<f64>,
    #[serde(rename = "sleepSecs")]
    pub sleep_secs: Option<f64>,
    #[serde(rename = "sleepScore")]
    pub sleep_score: Option<f64>,
    pub readiness: Option<f64>,
}

/// A completed activity.
#[derive(Debug, Clone, Deserialize)]
pub struct Activity {
    /// Local start time, e.g. `2026-11-14T07:30:00`.
    pub start_date_local: Option<String>,
    pub name: Option<String>,
    /// intervals.icu sport type: "Ride", "Run", "Swim", "VirtualRide", ...
    #[serde(rename = "type")]
    pub kind: Option<String>,
    /// Seconds.
    pub moving_time: Option<f64>,
    /// Metres.
    pub distance: Option<f64>,
    pub icu_training_load: Option<f64>,
    /// Average power in watts (bike, rowing, sometimes run).
    #[serde(alias = "icu_average_watts")]
    pub average_watts: Option<f64>,
    /// Normalized (weighted average) power in watts.
    #[serde(rename = "weighted_avg_watts", alias = "icu_weighted_avg_watts")]
    pub normalized_watts: Option<f64>,
    /// Average heart rate in bpm.
    #[serde(rename = "average_heartrate", alias = "icu_average_hr")]
    pub average_heartrate: Option<f64>,
    /// Average speed in metres per second; derived from it for run/swim pace.
    pub average_speed: Option<f64>,
    /// Intensity as a percentage of FTP: `82.0` is IF 0.82.
    #[serde(rename = "icu_intensity")]
    pub intensity_pct: Option<f64>,
    /// Where intervals.icu got the activity, e.g. `STRAVA`, `GARMIN_CONNECT`.
    pub source: Option<String>,
    /// intervals.icu's marker on Strava stubs: "STRAVA activities are not
    /// available via the API".
    #[serde(rename = "_note")]
    pub note: Option<String>,
}

impl Activity {
    /// True when Strava hides this activity from API consumers. Since November
    /// 2024 intervals.icu may only return `id` and `start_date_local` for a
    /// Strava-sourced activity, so the type and every metric are missing even
    /// though the session exists and is visible in the intervals.icu UI.
    pub fn is_strava_hidden(&self) -> bool {
        self.note.is_some()
            || self
                .source
                .as_deref()
                .is_some_and(|s| s.eq_ignore_ascii_case("strava"))
    }
}
