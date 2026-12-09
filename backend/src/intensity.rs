//! Compact intensity profiles for the calendar.
//!
//! A profile is the shape of a session: consecutive slices of time, each with a
//! training zone. Completed activities are bucketed from intervals.icu streams;
//! planned workouts come from the resolved `workout_doc`. The frontend only has
//! to paint the slices, so no zone or threshold logic lives in TypeScript.

use std::time::Duration;

use serde::Serialize;
use tokio::task::JoinSet;

use crate::client::IntervalsClient;
use crate::models::{Activity, Stream, Target, WorkoutDoc, WorkoutStep};

/// Zone 5 is the hardest colour the calendar has; wider athlete zone sets fold
/// into it.
const MAX_ZONE: u8 = 5;

/// How many recent activities get stream requests. The calendar shows a week,
/// and a single stream can be several megabytes.
const MAX_PROFILED_ACTIVITIES: usize = 12;

/// A per-second stream is reduced to this many buckets before it is sent.
const MAX_BUCKETS: usize = 80;

/// A runaway repeat count must not produce an unbounded list of slices.
const MAX_STEP_SLICES: usize = 2_000;

const STREAM_TIMEOUT: Duration = Duration::from_secs(12);

/// Fallback power-zone boundaries as a percentage of FTP.
const POWER_PCT_BOUNDS: [f64; 4] = [55.0, 75.0, 90.0, 105.0];
/// Fallback heart-rate zones as a percentage of LTHR.
const HR_PCT_BOUNDS: [f64; 4] = [80.0, 89.0, 93.0, 99.0];
/// Fallback pace zones as a percentage of threshold speed.
const PACE_PCT_BOUNDS: [f64; 4] = [80.0, 89.0, 94.0, 99.0];

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Profile {
    pub segments: Vec<Slice>,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Slice {
    pub seconds: f64,
    /// 1 (easy) to 5 (hardest).
    pub zone: u8,
}

impl Profile {
    /// Builds a profile, dropping empty slices and joining neighbours in the
    /// same zone so a steady hour is one rectangle, not eighty.
    fn from_slices(slices: Vec<Slice>) -> Option<Self> {
        let mut merged: Vec<Slice> = Vec::new();

        for slice in slices {
            if !(slice.seconds > 0.0) || !slice.seconds.is_finite() {
                continue;
            }
            let slice = Slice {
                zone: slice.zone.clamp(1, MAX_ZONE),
                ..slice
            };
            match merged.last_mut() {
                Some(last) if last.zone == slice.zone => last.seconds += slice.seconds,
                _ => merged.push(slice),
            }
        }

        (!merged.is_empty()).then_some(Self { segments: merged })
    }
}

/// Streams for the most recent activities, in the same order as `activities`.
/// A missing stream, a Strava-hidden session or an API error only leaves that
/// row without a graph; it never fails the calendar.
pub async fn activity_profiles(
    client: &IntervalsClient,
    activities: &[Activity],
) -> Vec<Option<Profile>> {
    let mut profiles = vec![None; activities.len()];

    let mut candidates: Vec<usize> = activities
        .iter()
        .enumerate()
        .filter(|(_, activity)| activity.id.is_some() && !activity.is_strava_hidden())
        .map(|(index, _)| index)
        .collect();
    candidates.sort_by(|&a, &b| {
        activities[b]
            .start_date_local
            .cmp(&activities[a].start_date_local)
    });
    candidates.truncate(MAX_PROFILED_ACTIVITIES);

    let mut tasks = JoinSet::new();
    for index in candidates {
        let client = client.clone();
        let activity = activities[index].clone();
        let id = activity.id.clone().expect("candidates all have an id");

        tasks.spawn(async move {
            let profile = match tokio::time::timeout(STREAM_TIMEOUT, client.streams(&id)).await {
                Ok(Ok(streams)) => {
                    profile_from_streams(&activity, &streams).or_else(|| session_profile(&activity))
                }
                Ok(Err(err)) => {
                    eprintln!("no streams for activity {id}: {err:#}");
                    session_profile(&activity)
                }
                Err(_) => {
                    eprintln!("streams for activity {id} timed out");
                    session_profile(&activity)
                }
            };
            (index, profile)
        });
    }

    while let Some(result) = tasks.join_next().await {
        if let Ok((index, profile)) = result {
            profiles[index] = profile;
        }
    }

    profiles
}

/// Buckets one activity's streams into colour slices. Power is preferred, then
/// heart rate, then pace; each needs its threshold from the activity itself.
pub fn profile_from_streams(activity: &Activity, streams: &[Stream]) -> Option<Profile> {
    let stream = |kind: &str| {
        streams
            .iter()
            .find(|stream| stream.kind == kind)
            .map(|stream| stream.data.as_slice())
    };
    let time = stream("time");
    let samples = streams.iter().map(|stream| stream.data.len()).max()?;
    if samples == 0 {
        return None;
    }

    let total = time
        .and_then(|time| time.last().copied().flatten())
        .filter(|seconds| seconds.is_finite() && *seconds > 0.0)
        .or(activity
            .moving_time
            .filter(|seconds| seconds.is_finite() && *seconds > 0.0))
        .unwrap_or(samples as f64);

    let watts = stream("watts")
        .filter(|values| values.iter().flatten().any(|watts| *watts > 0.0));
    let heart = stream("heartrate")
        .filter(|values| values.iter().flatten().any(|hr| *hr > 0.0));
    let speed = stream("velocity_smooth")
        .filter(|values| values.iter().flatten().any(|speed| *speed > 0.0));

    let (values, metric) = match (watts, activity.ftp.filter(|ftp| *ftp > 0.0)) {
        (Some(watts), Some(ftp)) => (watts, Metric::Power(ftp)),
        _ if heart.is_some()
            && (activity.hr_zones.as_ref().is_some_and(|zones| !zones.is_empty())
                || activity.lthr.is_some()) =>
        {
            (heart?, Metric::HeartRate)
        }
        _ if speed.is_some() && activity.threshold_pace.is_some_and(|pace| pace > 0.0) => {
            (speed?, Metric::Speed(activity.threshold_pace?))
        }
        _ => return session_profile(activity),
    };

    // Short sessions get one bucket per second instead of 80 mostly empty ones.
    let buckets = (total.ceil() as usize).clamp(1, MAX_BUCKETS);
    let bucket_seconds = (total / buckets as f64).max(1.0);
    let mut sums = vec![0.0; buckets];
    let mut counts = vec![0usize; buckets];

    for (index, value) in values.iter().enumerate().take(samples) {
        let Some(value) = value.filter(|value| value.is_finite() && *value > 0.0) else {
            continue;
        };
        let seconds = time
            .and_then(|time| time.get(index).copied().flatten())
            .unwrap_or(index as f64);
        let bucket = ((seconds / bucket_seconds).floor() as usize).min(buckets - 1);
        sums[bucket] += value;
        counts[bucket] += 1;
    }

    let slices = (0..buckets)
        .map(|bucket| {
            let seconds = if bucket + 1 == buckets {
                total - bucket_seconds * bucket as f64
            } else {
                bucket_seconds
            };
            let zone = if counts[bucket] == 0 {
                1
            } else {
                metric.zone(activity, sums[bucket] / counts[bucket] as f64)
            };
            Slice {
                seconds: seconds.max(0.0),
                zone,
            }
        })
        .collect();

    Profile::from_slices(slices)
}

/// One flat colour for a session whose streams are unavailable, using the
/// activity's own intensity. A bar with no shape is still better than text.
pub fn session_profile(activity: &Activity) -> Option<Profile> {
    let seconds = activity.moving_time.filter(|seconds| *seconds > 0.0)?;
    let intensity = activity.intensity_pct.filter(|pct| *pct > 0.0)?;

    Profile::from_slices(vec![Slice {
        seconds,
        zone: power_zone(intensity, activity.power_zones.as_deref()),
    }])
}

/// The profile of a planned workout, from the steps intervals.icu resolved out
/// of the workout text. Distance-based steps carry a duration too.
pub fn profile_for_planned(doc: &WorkoutDoc) -> Option<Profile> {
    let steps = doc.steps.as_ref().filter(|steps| !steps.is_empty())?;
    let mut slices = Vec::new();
    flatten_steps(steps, doc, &mut slices);
    Profile::from_slices(slices)
}

fn flatten_steps(steps: &[WorkoutStep], doc: &WorkoutDoc, slices: &mut Vec<Slice>) {
    for step in steps {
        let reps = step.reps.unwrap_or(1).clamp(1, 30);
        if let Some(children) = &step.steps {
            for _ in 0..reps {
                flatten_steps(children, doc, slices);
                if slices.len() >= MAX_STEP_SLICES {
                    return;
                }
            }
            continue;
        }

        let Some(seconds) = step.duration.filter(|seconds| *seconds > 0.0) else {
            continue;
        };
        let zone = step_zone(step, doc);
        for _ in 0..reps {
            slices.push(Slice { seconds, zone });
            if slices.len() >= MAX_STEP_SLICES {
                return;
            }
        }
    }
}

fn step_zone(step: &WorkoutStep, doc: &WorkoutDoc) -> u8 {
    if let Some(power) = &step.power {
        return target_zone(power, TargetKind::Power, doc);
    }
    if let Some(hr) = &step.hr {
        return target_zone(hr, TargetKind::HeartRate, doc);
    }
    if let Some(pace) = &step.pace {
        return target_zone(pace, TargetKind::Pace, doc);
    }
    1
}

#[derive(Clone, Copy)]
enum TargetKind {
    Power,
    HeartRate,
    Pace,
}

fn target_zone(target: &Target, kind: TargetKind, doc: &WorkoutDoc) -> u8 {
    let Some(value) = target_value(target) else {
        return 1;
    };
    let units = target.units.as_deref().unwrap_or("").to_ascii_lowercase();

    // "Z2 Pace" and friends arrive as a zone number, already meaningful.
    if units.contains("zone") {
        return value.round().clamp(1.0, MAX_ZONE as f64) as u8;
    }

    let percent = match kind {
        TargetKind::Power => target_percent(target, doc.ftp),
        TargetKind::HeartRate => target_percent(target, doc.lthr),
        TargetKind::Pace => target_percent(target, doc.threshold_pace),
    };

    match (kind, percent) {
        (TargetKind::Power, Some(pct)) => power_zone(pct, None),
        (TargetKind::HeartRate, Some(pct)) => percent_zone(pct, &HR_PCT_BOUNDS),
        (TargetKind::Pace, Some(pct)) => percent_zone(pct, &PACE_PCT_BOUNDS),
        _ => 1,
    }
}

/// A target's number, averaging a ramp's range.
fn target_value(target: &Target) -> Option<f64> {
    target
        .value
        .or_else(|| match (target.start, target.end) {
            (Some(start), Some(end)) => Some((start + end) / 2.0),
            (Some(start), None) => Some(start),
            (None, Some(end)) => Some(end),
            _ => None,
        })
        .filter(|value| value.is_finite())
}

/// A target as a percentage of the sport's reference (FTP, LTHR, threshold
/// speed). `reference` is in m/s for pace.
fn target_percent(target: &Target, reference: Option<f64>) -> Option<f64> {
    let units = target.units.as_deref().unwrap_or("").to_ascii_lowercase();
    let value = target_value(target)?;
    if units.contains('%') {
        return Some(value);
    }

    let reference = reference.filter(|reference| *reference > 0.0)?;
    if units == "watts" || units == "bpm" {
        return Some(value / reference * 100.0);
    }
    // Absolute pace in seconds, converted back to a speed ratio.
    if units.contains("secs/100m") {
        return Some(100.0 / reference / value * 100.0);
    }
    if units.contains("secs/km") || units.contains("secs/mile") {
        let metres = if units.contains("mile") { 1609.34 } else { 1000.0 };
        return Some(metres / reference / value * 100.0);
    }
    None
}

fn power_zone(pct: f64, bounds: Option<&[f64]>) -> u8 {
    match bounds.filter(|bounds| !bounds.is_empty()) {
        Some(bounds) => zone_from_bounds(pct, bounds),
        None => zone_from_bounds(pct, &POWER_PCT_BOUNDS),
    }
}

fn percent_zone(pct: f64, bounds: &[f64]) -> u8 {
    zone_from_bounds(pct, bounds)
}

/// The first bound at or above `value` gives the zone; anything harder than the
/// last bound is the last zone, folded down to the five calendar colours.
fn zone_from_bounds(value: f64, bounds: &[f64]) -> u8 {
    let zone = bounds
        .iter()
        .position(|bound| value <= *bound)
        .map_or(bounds.len() as u8 + 1, |index| index as u8 + 1);
    zone.clamp(1, MAX_ZONE)
}

enum Metric {
    Power(f64),
    HeartRate,
    Speed(f64),
}

impl Metric {
    fn zone(&self, activity: &Activity, value: f64) -> u8 {
        match *self {
            Metric::Power(ftp) => power_zone(value / ftp * 100.0, activity.power_zones.as_deref()),
            Metric::HeartRate => heart_rate_zone(activity, value).unwrap_or(1),
            Metric::Speed(threshold) => pace_zone(activity, value / threshold * 100.0),
        }
    }
}

fn heart_rate_zone(activity: &Activity, bpm: f64) -> Option<u8> {
    if let Some(bounds) = activity.hr_zones.as_deref().filter(|bounds| !bounds.is_empty()) {
        return Some(zone_from_bounds(bpm, bounds));
    }
    let lthr = activity.lthr.filter(|lthr| *lthr > 0.0)?;
    Some(percent_zone(bpm / lthr * 100.0, &HR_PCT_BOUNDS))
}

fn pace_zone(activity: &Activity, pct: f64) -> u8 {
    match activity
        .pace_zones
        .as_deref()
        .filter(|bounds| !bounds.is_empty())
    {
        Some(bounds) => zone_from_bounds(pct, bounds),
        None => percent_zone(pct, &PACE_PCT_BOUNDS),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::models::{Stream, Target, WorkoutDoc, WorkoutStep};

    fn stream(kind: &str, data: Vec<f64>) -> Stream {
        Stream {
            kind: kind.to_string(),
            data: data.into_iter().map(Some).collect(),
        }
    }

    fn steady_activity() -> Activity {
        Activity {
            moving_time: Some(60.0),
            ftp: Some(250.0),
            intensity_pct: Some(80.0),
            ..Default::default()
        }
    }

    fn target(value: f64, units: &str) -> Option<Target> {
        Some(Target {
            value: Some(value),
            units: Some(units.to_string()),
            ..Default::default()
        })
    }

    fn step(seconds: f64, target: Option<Target>) -> WorkoutStep {
        WorkoutStep {
            duration: Some(seconds),
            power: target,
            ..Default::default()
        }
    }

    #[test]
    fn a_power_stream_is_bucketed_into_zone_colours() {
        let activity = steady_activity();
        let time: Vec<f64> = (0..=60).map(|second| second as f64).collect();
        let watts = vec![200.0; 61]; // 80% of 250 W -> Z3

        let profile =
            profile_from_streams(&activity, &[stream("time", time), stream("watts", watts)])
                .unwrap();

        assert_eq!(profile.segments.len(), 1);
        assert_eq!(profile.segments[0].zone, 3);
        assert!((profile.segments[0].seconds - 60.0).abs() < 0.01);
    }

    #[test]
    fn heart_rate_is_used_when_power_is_missing() {
        let activity = Activity {
            moving_time: Some(60.0),
            hr_zones: Some(vec![120.0, 140.0, 160.0, 175.0]),
            ..Default::default()
        };
        let time: Vec<f64> = (0..=60).map(|second| second as f64).collect();
        let heartrate = vec![150.0; 61];

        let profile =
            profile_from_streams(&activity, &[stream("time", time), stream("heartrate", heartrate)])
                .unwrap();

        assert_eq!(profile.segments[0].zone, 3);
    }

    #[test]
    fn a_ride_without_streams_falls_back_to_one_session_colour() {
        let profile = session_profile(&steady_activity()).unwrap();
        assert_eq!(profile.segments, vec![Slice { seconds: 60.0, zone: 3 }]);
    }

    #[test]
    fn planned_repeats_keep_their_pattern() {
        let doc = WorkoutDoc {
            steps: Some(vec![
                step(600.0, target(55.0, "%ftp")),
                WorkoutStep {
                    reps: Some(2),
                    steps: Some(vec![
                        step(120.0, target(4.0, "power_zone")),
                        step(60.0, target(1.0, "power_zone")),
                    ]),
                    ..Default::default()
                },
                step(300.0, target(75.0, "%ftp")),
            ]),
            ..Default::default()
        };

        let profile = profile_for_planned(&doc).unwrap();

        assert_eq!(
            profile.segments,
            vec![
                Slice { seconds: 600.0, zone: 1 },
                Slice { seconds: 120.0, zone: 4 },
                Slice { seconds: 60.0, zone: 1 },
                Slice { seconds: 120.0, zone: 4 },
                Slice { seconds: 60.0, zone: 1 },
                Slice { seconds: 300.0, zone: 2 },
            ]
        );
    }

    #[test]
    fn planned_swim_steps_use_their_resolved_duration() {
        let doc = WorkoutDoc {
            steps: Some(vec![
                WorkoutStep {
                    duration: Some(150.0),
                    pace: target(2.0, "pace_zone"),
                    ..Default::default()
                },
                WorkoutStep {
                    duration: Some(120.0),
                    pace: target(1.0, "pace_zone"),
                    ..Default::default()
                },
            ]),
            ..Default::default()
        };

        let profile = profile_for_planned(&doc).unwrap();
        assert_eq!(
            profile.segments,
            vec![
                Slice { seconds: 150.0, zone: 2 },
                Slice { seconds: 120.0, zone: 1 },
            ]
        );
    }

    #[test]
    fn hard_zone_sets_fold_into_the_last_colour() {
        assert_eq!(zone_from_bounds(130.0, &[55.0, 75.0, 90.0, 105.0, 120.0, 150.0]), 5);
        assert_eq!(zone_from_bounds(10.0, &[55.0, 75.0, 90.0, 105.0]), 1);
    }
}
