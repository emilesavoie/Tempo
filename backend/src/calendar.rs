//! Writing planned workouts to the intervals.icu calendar.
//!
//! Events are created with the bulk "upsert" endpoint, matched on our own
//! `external_id`. That makes writes idempotent: sending the same event twice
//! updates it instead of duplicating it, and we can delete exactly what we
//! created without touching anything else on your calendar.

use chrono::{Duration, NaiveDate};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// External id of the throw-away event used by `write-test`. `--cleanup`
/// deletes by this id, so it can never touch a real workout.
pub const TEST_EXTERNAL_ID: &str = "tricoach-write-test";

/// A calendar event to create.
#[derive(Debug, Clone, Serialize, PartialEq)]
pub struct NewEvent {
    /// "WORKOUT" for a planned session.
    pub category: String,
    /// Local time, e.g. `2026-11-16T06:00:00`.
    pub start_date_local: String,
    /// intervals.icu sport type: "Run", "Ride", "Swim", ...
    #[serde(rename = "type")]
    pub kind: String,
    pub name: String,
    /// intervals.icu workout text, e.g. `- 10m 65%`.
    pub description: String,
    pub external_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub moving_time: Option<u32>,
}

/// A tiny, obviously fake workout for checking that writing works.
pub fn test_event(date: NaiveDate) -> NewEvent {
    NewEvent {
        category: "WORKOUT".into(),
        start_date_local: format!("{date}T06:00:00"),
        kind: "Run".into(),
        name: "tricoach write test (safe to delete)".into(),
        description: "- 10m 65%".into(),
        external_id: TEST_EXTERNAL_ID.into(),
        // Left unset on purpose: we want to see whether intervals.icu works
        // out the duration from the description text, since that is what the
        // real planner will rely on.
        moving_time: None,
    }
}

/// How far ahead the coach may schedule a session. Bounds what a bad date from
/// the model can do.
pub const MAX_PROPOSAL_DAYS_AHEAD: i64 = 120;

/// Start time used for every proposed session. intervals.icu wants a local
/// timestamp; the athlete can drag the event to the real time afterwards.
const PROPOSAL_START_TIME: &str = "T06:00:00";

/// A session the coach designed. It is only a suggestion until the athlete
/// confirms it; nothing is written to intervals.icu before that.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WorkoutProposal {
    /// Local date, `YYYY-MM-DD`.
    pub date: NaiveDate,
    /// intervals.icu sport type: "Ride", "VirtualRide", "Run", "Swim", ...
    #[serde(rename = "type")]
    pub kind: String,
    pub name: String,
    /// Planned moving time in minutes.
    #[serde(default)]
    pub duration_min: Option<u32>,
    /// intervals.icu workout text, one step per line.
    pub description: String,
}

impl WorkoutProposal {
    /// Cleans up what the model produced and checks it is safe to write.
    /// `today` comes from the server, never from the model.
    pub fn validate(mut self, today: NaiveDate) -> Result<Self, String> {
        self.kind = normalise_kind(&self.kind)
            .ok_or_else(|| format!("unknown workout type {:?}", self.kind))?;

        self.name = truncate_chars(self.name.trim(), 80);
        if self.name.is_empty() {
            return Err("the workout needs a name".into());
        }

        self.description = self.description.trim().to_string();
        if self.description.is_empty() {
            return Err("the workout needs a description".into());
        }
        if self.description.chars().count() > 4000 {
            return Err("the workout description is too long".into());
        }

        if self.date < today {
            return Err(format!("{} is in the past", self.date));
        }
        if self.date > today + Duration::days(MAX_PROPOSAL_DAYS_AHEAD) {
            return Err(format!(
                "{} is more than {MAX_PROPOSAL_DAYS_AHEAD} days away",
                self.date
            ));
        }

        if let Some(minutes) = self.duration_min {
            if !(5..=600).contains(&minutes) {
                return Err(format!("a duration of {minutes} minutes is not plausible"));
            }
        }

        Ok(self)
    }

    /// The calendar event to upsert. The external id is derived from the date
    /// and name, so confirming the same session twice updates it instead of
    /// leaving two copies on the calendar.
    pub fn to_new_event(&self) -> NewEvent {
        NewEvent {
            category: "WORKOUT".into(),
            start_date_local: format!("{}{PROPOSAL_START_TIME}", self.date),
            kind: self.kind.clone(),
            name: self.name.clone(),
            description: self.description.clone(),
            external_id: format!("tricoach-workout-{}-{}", self.date, slug(&self.name)),
            moving_time: self.duration_min.map(|minutes| minutes * 60),
        }
    }
}

/// Accepts the words an athlete or a model may use for a sport and returns the
/// intervals.icu type, or `None` for anything unrecognised.
fn normalise_kind(raw: &str) -> Option<String> {
    let kind = match raw.trim().to_ascii_lowercase().as_str() {
        "ride" | "bike" | "bike ride" | "cycling" | "cycle" => "Ride",
        "virtualride" | "virtual ride" | "indoor ride" | "trainer" | "zwift" => "VirtualRide",
        "run" | "running" | "jog" => "Run",
        "virtualrun" | "virtual run" | "treadmill" | "treadmill run" => "VirtualRun",
        "swim" | "swimming" | "pool swim" => "Swim",
        "openwaterswim" | "open water swim" => "OpenWaterSwim",
        "weighttraining" | "weight training" | "strength" | "gym" | "weights" => {
            "WeightTraining"
        }
        "workout" | "other" => "Workout",
        _ => return None,
    };
    Some(kind.into())
}

fn slug(text: &str) -> String {
    let mut slug: String = text
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '-' })
        .collect();
    while slug.contains("--") {
        slug = slug.replace("--", "-");
    }
    slug.trim_matches('-').chars().take(40).collect()
}

fn truncate_chars(text: &str, max: usize) -> String {
    text.chars().take(max).collect()
}

/// Best-effort extraction of event ids from an upsert response (an array of
/// event objects, each with a numeric `id`).
pub fn event_ids(response: &Value) -> Vec<i64> {
    response
        .as_array()
        .map(|events| {
            events
                .iter()
                .filter_map(|e| e.get("id").and_then(Value::as_i64))
                .collect()
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn serialises_with_the_field_names_intervals_icu_expects() {
        let date = NaiveDate::from_ymd_opt(2026, 11, 16).unwrap();
        let v = serde_json::to_value(test_event(date)).unwrap();
        assert_eq!(
            v,
            json!({
                "category": "WORKOUT",
                "start_date_local": "2026-11-16T06:00:00",
                "type": "Run",
                "name": "tricoach write test (safe to delete)",
                "description": "- 10m 65%",
                "external_id": "tricoach-write-test"
            })
        );
    }

    #[test]
    fn moving_time_is_included_only_when_set() {
        let date = NaiveDate::from_ymd_opt(2026, 11, 16).unwrap();
        let mut e = test_event(date);
        e.moving_time = Some(600);
        let v = serde_json::to_value(&e).unwrap();
        assert_eq!(v["moving_time"], json!(600));
    }

    #[test]
    fn extracts_ids_from_an_upsert_response() {
        let resp = json!([{"id": 33375903, "category": "WORKOUT"}, {"id": 7}]);
        assert_eq!(event_ids(&resp), vec![33375903, 7]);
    }

    #[test]
    fn unexpected_response_shapes_yield_no_ids_instead_of_failing() {
        assert!(event_ids(&json!({"error": "nope"})).is_empty());
        assert!(event_ids(&Value::Null).is_empty());
    }

    fn d(s: &str) -> NaiveDate {
        NaiveDate::parse_from_str(s, "%Y-%m-%d").unwrap()
    }

    fn proposal() -> WorkoutProposal {
        WorkoutProposal {
            date: d("2026-12-06"),
            kind: "bike".into(),
            name: "Endurance 90".into(),
            duration_min: Some(90),
            description: "- 10m 55%\n- 70m 70%\n- 10m 55%".into(),
        }
    }

    #[test]
    fn sport_aliases_become_intervals_icu_types() {
        let today = d("2026-12-05");
        for (input, expected) in [
            ("bike", "Ride"),
            ("Indoor ride", "VirtualRide"),
            ("running", "Run"),
            ("SWIM", "Swim"),
            ("strength", "WeightTraining"),
        ] {
            let mut p = proposal();
            p.kind = input.into();
            assert_eq!(p.validate(today).unwrap().kind, expected, "{input}");
        }
    }

    #[test]
    fn an_unknown_sport_is_rejected() {
        let mut p = proposal();
        p.kind = "underwater hockey".into();
        assert!(p.validate(d("2026-12-05")).is_err());
    }

    #[test]
    fn past_and_far_future_dates_are_rejected() {
        let today = d("2026-12-05");

        let mut past = proposal();
        past.date = d("2026-12-04");
        assert!(past.validate(today).is_err());

        let mut far = proposal();
        far.date = d("2027-12-31");
        assert!(far.validate(today).is_err());

        // Today itself is fine: the athlete may be scheduling for later today.
        let mut todays = proposal();
        todays.date = today;
        assert!(todays.validate(today).is_ok());
    }

    #[test]
    fn implausible_durations_and_empty_fields_are_rejected() {
        let today = d("2026-12-05");

        let mut long = proposal();
        long.duration_min = Some(900);
        assert!(long.validate(today).is_err());

        let mut unnamed = proposal();
        unnamed.name = "   ".into();
        assert!(unnamed.validate(today).is_err());

        let mut empty = proposal();
        empty.description = "  ".into();
        assert!(empty.validate(today).is_err());
    }

    #[test]
    fn a_validated_proposal_becomes_a_calendar_event() {
        let p = proposal().validate(d("2026-12-05")).unwrap();
        let event = p.to_new_event();
        assert_eq!(event.start_date_local, "2026-12-06T06:00:00");
        assert_eq!(event.kind, "Ride");
        assert_eq!(event.moving_time, Some(5400));
        assert_eq!(event.external_id, "tricoach-workout-2026-12-06-endurance-90");
    }

    #[test]
    fn the_same_session_confirmed_twice_keeps_one_external_id() {
        let today = d("2026-12-05");
        let first = proposal().validate(today).unwrap().to_new_event();
        let mut second = proposal();
        second.duration_min = Some(100);
        let second = second.validate(today).unwrap().to_new_event();
        assert_eq!(first.external_id, second.external_id);
        assert_ne!(first.moving_time, second.moving_time);
    }
}
