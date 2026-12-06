//! Raw shapes of what intervals.icu returns.
//!
//! Almost everything is `Option` on purpose: the API omits fields you don't
//! log (no HRV strap, no sleep tracker, a manually entered activity...), and
//! a missing field must not make the whole request fail. Unknown fields are
//! ignored by serde, so we only declare what we use.

// Some fields (readiness, sleep score, ...) are parsed now but only used by the
// upcoming readiness rules. Remove this once they are.
#![allow(dead_code)]


use serde::{Deserialize, Serialize};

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
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct Activity {
    /// intervals.icu's activity id, needed to fetch its streams. It is a
    /// string in the API because ids do not fit in a 32-bit number.
    #[serde(skip_serializing)]
    pub id: Option<String>,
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
    /// FTP in watts used for this activity's power zones.
    #[serde(rename = "icu_ftp", skip_serializing)]
    pub ftp: Option<f64>,
    /// Upper bound of each power zone, as a percentage of FTP.
    #[serde(rename = "icu_power_zones", skip_serializing)]
    pub power_zones: Option<Vec<f64>>,
    /// Upper bound of each heart-rate zone, in bpm.
    #[serde(rename = "icu_hr_zones", skip_serializing)]
    pub hr_zones: Option<Vec<f64>>,
    /// Lactate threshold heart rate, in bpm.
    #[serde(skip_serializing)]
    pub lthr: Option<f64>,
    /// Threshold pace, in metres per second.
    #[serde(skip_serializing)]
    pub threshold_pace: Option<f64>,
    /// Upper bound of each pace zone, as a percentage of threshold speed.
    #[serde(skip_serializing)]
    pub pace_zones: Option<Vec<f64>>,
    /// Where intervals.icu got the activity, e.g. `STRAVA`, `GARMIN_CONNECT`.
    pub source: Option<String>,
    /// intervals.icu's marker on Strava stubs: "STRAVA activities are not
    /// available via the API".
    #[serde(rename = "_note")]
    pub note: Option<String>,
}

/// One entry of the intervals.icu calendar. Only `WORKOUT` categories are
/// returned by `/api/calendar`; the rest (notes, races, holidays) stay on
/// intervals.icu's own calendar view.
#[derive(Debug, Clone, Default, Deserialize, Serialize)]
pub struct Event {
    pub id: Option<i64>,
    /// `WORKOUT`, `NOTE`, `RACE_A`, ...
    pub category: Option<String>,
    /// Local start time, e.g. `2026-12-06T06:00:00`.
    pub start_date_local: Option<String>,
    /// intervals.icu sport type: "Ride", "Run", "Swim", ...
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub name: Option<String>,
    /// intervals.icu workout text, e.g. `- 10m 65%`.
    pub description: Option<String>,
    /// Planned moving time in seconds.
    pub moving_time: Option<f64>,
    pub external_id: Option<String>,
    /// Structured steps intervals.icu derives from the workout text. The UI
    /// draws these instead of the text, so it is not serialised.
    #[serde(skip_serializing)]
    pub workout_doc: Option<WorkoutDoc>,
}

/// The resolved structure of a planned workout. Only the fields the intensity
/// profile reads are declared.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct WorkoutDoc {
    pub steps: Option<Vec<WorkoutStep>>,
    pub ftp: Option<f64>,
    pub lthr: Option<f64>,
    pub threshold_pace: Option<f64>,
}

#[derive(Debug, Clone, Default, Deserialize)]
pub struct WorkoutStep {
    /// Seconds. intervals.icu resolves distance-based steps to a duration.
    pub duration: Option<f64>,
    pub distance: Option<f64>,
    /// Repeat count for `steps`; `None` means once.
    pub reps: Option<u32>,
    pub steps: Option<Vec<WorkoutStep>>,
    pub power: Option<Target>,
    pub hr: Option<Target>,
    pub pace: Option<Target>,
}

/// A step target, e.g. `{"value": 85, "units": "%ftp"}` or
/// `{"start": 55, "end": 75, "units": "%ftp"}` for a ramp.
#[derive(Debug, Clone, Default, Deserialize)]
pub struct Target {
    pub value: Option<f64>,
    pub start: Option<f64>,
    pub end: Option<f64>,
    pub units: Option<String>,
}

/// One data channel of an activity, e.g. `time`, `watts` or `heartrate`.
#[derive(Debug, Clone, Deserialize)]
pub struct Stream {
    #[serde(rename = "type")]
    pub kind: String,
    /// Missing samples (a dropped HR strap, a paused device) arrive as null.
    #[serde(default)]
    pub data: Vec<Option<f64>>,
}

impl Event {
    /// True for sessions planned on the calendar, as opposed to notes, races
    /// or the other categories intervals.icu stores in the same feed.
    pub fn is_workout(&self) -> bool {
        self.category
            .as_deref()
            .is_some_and(|category| category.eq_ignore_ascii_case("WORKOUT"))
    }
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

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn calendar_events_parse_the_fields_the_ui_needs() {
        let event: Event = serde_json::from_value(json!({
            "id": 33375903,
            "category": "WORKOUT",
            "start_date_local": "2026-12-07T06:00:00",
            "type": "Ride",
            "name": "Endurance 90",
            "description": "- 10m 55%\n- 70m 70%",
            "moving_time": 5400,
            "external_id": "tricoach-workout-2026-12-07-endurance-90"
        }))
        .unwrap();

        assert_eq!(event.kind.as_deref(), Some("Ride"));
        assert_eq!(event.moving_time, Some(5400.0));
        assert!(event.is_workout());
    }

    #[test]
    fn only_the_workout_category_counts_as_a_planned_session() {
        let note: Event = serde_json::from_value(json!({
            "category": "NOTE",
            "name": "Travel day"
        }))
        .unwrap();

        assert!(!note.is_workout());
        assert!(!Event::default().is_workout());
    }
}
