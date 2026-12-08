//! Chat module for AI-powered workout analysis and plan creation.
//!
//! Replies come from the Gemini API when `GEMINI_API_KEY` is set. The model can
//! be overridden with `GEMINI_MODEL` (defaults to `gemini-3.8-flash`). Without
//! a key the handler explains how to configure it instead of inventing an
//! answer.

use std::sync::Arc;
use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use chrono::Local;
use serde::Deserialize;
use serde_json::json;
use tokio::sync::mpsc;

use crate::calendar::WorkoutProposal;
use crate::config::Config;
use crate::history::Message;
use crate::models::Activity;
use crate::planner;
use crate::quota::QuotaTracker;
use crate::readiness::{Readiness, Verdict};
use crate::summary::Summary;

const DEFAULT_MODEL: &str = "gemini-3.8-flash";
const GEMINI_ENDPOINT: &str = "https://generativelanguage.googleapis.com/v1beta/models";

/// Sends chat replies over a channel. The HTTP handler currently collects the
/// chunks and returns one body; the channel keeps the door open for real SSE.
pub struct ChatHandler {
    /// `None` until a race and hours schedule have been configured. Nothing is
    /// assumed in that case; the model is told not to invent a race or volume.
    config: Option<Config>,
    api_key: Option<String>,
    model: String,
    /// Shared with the API's quota endpoint and the weekly review, so usage
    /// counts every call this app makes, not just the visible chat.
    quota: Arc<QuotaTracker>,
}

impl ChatHandler {
    pub fn new(config: Option<Config>, quota: Arc<QuotaTracker>) -> Self {
        Self {
            config,
            api_key: api_key(),
            model: Self::model_name(),
            quota,
        }
    }

    /// The Gemini model in use, for the quota panel.
    pub fn model_name() -> String {
        std::env::var("GEMINI_MODEL")
            .ok()
            .map(|model| model.trim().to_string())
            .filter(|model| !model.is_empty())
            .unwrap_or_else(|| DEFAULT_MODEL.to_string())
    }

    /// Whether a key is set at all; without one nothing is sent to Gemini.
    pub fn is_configured() -> bool {
        api_key().is_some()
    }

    /// Produce the reply for `user_query`, enriched with whatever training
    /// context is available. Errors are reported in-band so the chat UI can
    /// show them as an assistant message; the flag says whether asking again
    /// may succeed, so the UI can offer a retry.
    pub async fn handle_streaming(
        &self,
        user_query: String,
        dashboard_data: Option<(Summary, Readiness)>,
        activities: &[Activity],
        earlier_messages: &[Message],
        memory: &str,
    ) -> Result<(mpsc::Receiver<String>, bool)> {
        let (tx, rx) = mpsc::channel::<String>(32);
        let system_prompt =
            self.build_system_prompt(dashboard_data, activities, earlier_messages, memory);

        let (reply, retryable) = match &self.api_key {
            Some(api_key) => match self
                .call_gemini(api_key, &system_prompt, &user_query, earlier_messages)
                .await
            {
                Ok(text) if !text.trim().is_empty() => (text, false),
                Ok(_) => (
                    "The AI Coach returned an empty response. Try rephrasing your question."
                        .to_string(),
                    false,
                ),
                Err(err) => {
                    let retryable = err.downcast_ref::<TransientError>().is_some();
                    let reply = if retryable {
                        // Gemini's 5xx bodies are a wall of JSON; say what
                        // happened and let the athlete retry from the chat.
                        "The AI Coach is temporarily unavailable because Gemini is busy. \
                         Please try again in a moment."
                            .to_string()
                    } else {
                        format!("The AI Coach request failed: {err:#}")
                    };
                    (reply, retryable)
                }
            },
            None => (
                "AI Coach isn't configured yet. Set GEMINI_API_KEY in the backend \
                 environment and restart it, then try again."
                    .to_string(),
                false,
            ),
        };

        // Send in chunks so a future SSE handler can forward them incrementally.
        let chars: Vec<char> = reply.chars().collect();
        let chunk_size = 200;
        let mut start = 0;
        while start < chars.len() {
            let end = (start + chunk_size).min(chars.len());
            let chunk: String = chars[start..end].iter().collect();
            if tx.send(chunk).await.is_err() {
                break;
            }
            start = end;
        }

        Ok((rx, retryable))
    }

    /// One call to the Gemini `generateContent` endpoint, with the earlier
    /// messages of the conversation sent along so the coach remembers them.
    async fn call_gemini(
        &self,
        api_key: &str,
        system_prompt: &str,
        user_query: &str,
        earlier_messages: &[Message],
    ) -> Result<String> {
        let url = format!("{GEMINI_ENDPOINT}/{}:generateContent", self.model);
        let client = reqwest::Client::builder()
            // Gemini 3 can take a while even with light thinking; the request
            // used to be cut off at 120s while the model was still generating.
            .timeout(Duration::from_secs(180))
            .build()
            .context("could not build the HTTP client")?;

        let started = std::time::Instant::now();
        let level = thinking_level(&self.model);
        self.quota.record_request();
        let mut reply = post_gemini(
            &client,
            &url,
            api_key,
            &request_body(system_prompt, earlier_messages, user_query, level),
        )
        .await?;

        // A model or API version that does not know `thinkingConfig` answers
        // 400; fall back to the model's default thinking instead of failing.
        if reply.0 == reqwest::StatusCode::BAD_REQUEST && level.is_some() {
            eprintln!(
                "Gemini rejected thinkingConfig, retrying with the model default: {}",
                truncate(&reply.2, 200)
            );
            self.quota.record_request();
            reply = post_gemini(
                &client,
                &url,
                api_key,
                &request_body(system_prompt, earlier_messages, user_query, None),
            )
            .await?;
        }

        let (status, headers, text) = reply;
        let wait = retry_after(&headers);
        self.quota.record_response(status.as_u16(), wait, &text);

        if !status.is_success() {
            // The quota panel already has the numbers; the chat gets a sentence
            // with the reset time instead of Google's raw JSON.
            if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
                return Err(anyhow!(QuotaTracker::limit_message(wait, &text)));
            }
            let message = format!("Gemini returned {status}: {}", truncate(&text, 300));
            return Err(if is_transient(status) {
                transient(message)
            } else {
                anyhow!(message)
            });
        }

        let parsed: GeminiResponse =
            serde_json::from_str(&text).context("Gemini returned an unexpected response shape")?;

        let answer = extract_answer(parsed)?;
        eprintln!("AI Coach answered in {:.1}s", started.elapsed().as_secs_f64());
        Ok(answer)
    }

    fn build_system_prompt(
        &self,
        dashboard_data: Option<(Summary, Readiness)>,
        activities: &[Activity],
        earlier_messages: &[Message],
        memory: &str,
    ) -> String {
        let training = match &self.config {
            Some(cfg) => {
                let plan = planner::build_plan(cfg, Local::now().date_naive());
                match plan.weeks.first() {
                    Some(week) => format!(
                        "Race: {} on {}. Current phase: {} (target {:.1} h this week).",
                        cfg.race.name, cfg.race.date, week.phase, week.target_hours
                    ),
                    None => format!(
                        "Race: {} on {}. The race date has passed; no plan is scheduled.",
                        cfg.race.name, cfg.race.date
                    ),
                }
            }
            None => "No training config has been set up yet; do not assume a race date or weekly hours."
                .to_string(),
        };

        let data = match &dashboard_data {
            Some((summary, readiness)) => {
                let fitness = summary
                    .fitness
                    .as_ref()
                    .map(|f| format!("Fitness: CTL={:.1}, ATL={:.1}, TSB={:.1}", f.ctl, f.atl, f.tsb))
                    .unwrap_or_default();

                // Per-sport totals, not just the weekly total: otherwise the
                // model cannot tell whether any cycling was recorded, and
                // answers "no bike workouts" even when the week has one.
                // Newest first: the weeks come out of a BTreeMap in date order,
                // so `take(3)` used to describe the oldest three weeks.
                let weeks_text = summary
                    .weeks
                    .iter()
                    .rev()
                    .take(3)
                    .map(|w| {
                        let sports = w
                            .by_sport
                            .iter()
                            .map(|(sport, t)| {
                                format!(
                                    "{} {} sessions {:.1}h {:.1}km load {:.0}",
                                    sport.label(),
                                    t.sessions,
                                    t.hours,
                                    t.distance_km,
                                    t.load
                                )
                            })
                            .collect::<Vec<_>>()
                            .join(", ");
                        if sports.is_empty() {
                            format!("Week of {}: no sessions", w.week_start)
                        } else {
                            format!(
                                "Week of {}: {}h total ({sports})",
                                w.week_start, w.total_hours
                            )
                        }
                    })
                    .collect::<Vec<_>>()
                    .join(", ");

                let verdict_str = match readiness.verdict {
                    Verdict::Go => "GO",
                    Verdict::Easy => "EASY DAY",
                    Verdict::Rest => "REST",
                    Verdict::NoData => "NO DATA",
                };

                format!(
                    "Context Data:\nFitness: {}\n{}\nReadiness: {}",
                    if fitness.is_empty() { "unavailable" } else { &fitness },
                    weeks_text,
                    verdict_str
                )
            }
            None => {
                "Context Data: none available. Use general coaching knowledge and don't invent data."
                    .to_string()
            }
        };

        let workouts = format_recent_activities(activities);
        let today = Local::now().date_naive();
        let memory = if memory.trim().is_empty() {
            "Coach memory: empty. Save durable facts as they come up.".to_string()
        } else {
            format!(
                "Coach memory (notes you saved in earlier conversations; treat them as true \
                 unless the athlete corrects them):\n{memory}"
            )
        };
        let earlier = if earlier_messages.is_empty() {
            "This is the first message of the conversation."
        } else {
            "The earlier messages of this conversation are included; use them to stay \
             consistent, and don't ask again for something already answered."
        };

        format!(
            "You are Tempo AI - a triathlon training coach assistant.\n\
             Today is {}.\n{training}\n{data}\n{workouts}\n\n\
             {memory}\n\n\
             {earlier}\n\n\
             Your role:\n\
             - Analyze workouts and suggest improvements\n\
             - Create training plans based on phases (base, build, peak, taper)\n\
             - Provide feedback on intensity, volume, and recovery\n\
             - Suggest adjustments based on readiness signals\n\n\
             The recent workouts above were already fetched from intervals.icu. Analyse \
             those sessions directly instead of asking the athlete for duration, distance, \
             load, power, pace or heart rate that is listed. The weekly totals already \
             break activity down by sport (swim, bike, run, other): before saying a \
             discipline has nothing logged, check both those totals and the workouts below. \
             Ask only for what is genuinely \
             missing, such as how the session felt or what they wanted from it. The first \
             entry is the athlete's most recent workout: when the athlete asks about \
             \"my last workout\" (or the last ride, run, ...), analyse that entry. If it \
             has few or no metrics - a manually logged session, for example - say what is \
             known about it and ask for the missing specifics, but never push the athlete \
             to an older session or quietly analyse an older one instead. A session marked \
             \"Strava-synced session\" is a real recorded workout whose details Strava does \
             not let intervals.icu share through its API: that is never a manual entry, and \
             it is not evidence that a discipline was not trained. Explain that and suggest \
             connecting the device (Garmin, Zwift, Wahoo...) to intervals.icu directly, \
             rather than asking the athlete to type the numbers back in. Use the provided \
             context when available. Be concise but helpful. Keep answers in plain text \
             (no markdown tables).\n\n{REMEMBERING}\n\n{SCHEDULING}",
            today.format("%A, %Y-%m-%d")
        )
    }
}

/// Appended to the system prompt: how the coach keeps its memory small.
const REMEMBERING: &str = r#"Remembering:
- The earlier messages of this conversation are sent with every question. Older messages may be trimmed, so keep anything that must survive in the memory file below.
- When a durable fact about the athlete comes up (race goals, injuries, equipment, thresholds such as FTP or CSS, recurring schedule limits, strong preferences), append at the very end of your reply, on its own lines: [tricoach-memory]One short fact per line[/tricoach-memory]
- Save only facts worth recalling weeks later, one line each, written as a plain sentence. Never save the transcript, a one-off question, or your own advice, and never mention the memory block to the athlete."#;

/// Appended to the system prompt: how to propose a session the athlete can
/// confirm. The block is stripped from the visible reply, so the prose stays
/// readable and the athlete never sees raw JSON.
const SCHEDULING: &str = r#"Scheduling workouts:
- You cannot write to the calendar yourself. When the athlete asks you to schedule, add or plan a session on a date, design it, describe it briefly, then append exactly one proposal block at the very end of your reply, on its own lines:
[tricoach-workout]{"date":"2026-12-06","type":"VirtualRide","name":"Endurance 90","duration_min":90,"description":"- 10m 55%\n- 70m 70%\n- 10m 55%"}[/tricoach-workout]
- Fill the description with intervals.icu workout text, one step per line as "- <duration> <target>", for example "- 15m 60%" or "- 3x8m 105% 4m 55%". duration_min is the planned moving time in minutes; use the athlete's type names (Ride, VirtualRide, Run, Swim, WeightTraining).
- Swim sessions are written by distance, not duration. Steps are "- <distance>mtr <zone> Pace <cue>": distance in metres ends in "mtr" (plain "m" means minutes), the zone is "Z1 Pace" or "Z2 Pace", and the cue follows it ("easy", "steady", "drill"). Repeats go on the block header ("Drills 4x", "Main Set 3x"), the blocks are Warmup, Drills, Main Set and Cooldown, and a blank line separates the blocks. A 60 minute swim proposal looks like this:
[tricoach-workout]{"date":"2026-12-06","type":"Swim","name":"Technique + endurance","duration_min":60,"description":"Warmup\n- 200mtr Z1 Pace easy\n\nDrills 4x\n- 50mtr Z1 Pace drill\n\nMain Set 3x\n- 300mtr Z2 Pace steady\n- 50mtr Z1 Pace easy\n\nCooldown\n- 100mtr Z1 Pace easy"}[/tricoach-workout]
- Run sessions are written by duration with heart-rate targets. Steps are "- <minutes>m <zone> HR <cue>": minutes end in "m", the zone is "Z1 HR" or "Z2 HR", and the cue describes the effort ("easy", "relaxed aerobic", "steady"). The blocks are Warmup, Main Set and Cooldown, with a blank line between them. A 45 minute run proposal looks like this:
[tricoach-workout]{"date":"2026-12-06","type":"Run","name":"Aerobic base","duration_min":45,"description":"Warmup\n- 5m Z1 HR easy\n\nMain Set\n- 35m Z2 HR relaxed aerobic\n\nCooldown\n- 5m Z1 HR easy"}[/tricoach-workout]
- The block is only a proposal. The athlete sees a confirm button and decides; never say a session is on their calendar until they confirm.
- Only propose a date of today or later, and respect the phase and weekly hours above."#;

const MEMORY_OPEN: &str = "[tricoach-memory]";
const MEMORY_CLOSE: &str = "[/tricoach-memory]";
/// At most this many notes are taken from one reply; more is a model loop.
const MAX_NOTES_PER_REPLY: usize = 5;

const PROPOSAL_OPEN: &str = "[tricoach-workout]";
const PROPOSAL_CLOSE: &str = "[/tricoach-workout]";
const UNREADABLE_PROPOSAL: &str = "_(That workout could not be read. Ask me to design it again.)_";

/// Separates the visible answer from the facts the coach asked to remember.
/// The block is stored in `memory.md` and never shown to the athlete.
pub fn split_memory(reply: String) -> (String, Vec<String>) {
    let mut visible = String::new();
    let mut notes = Vec::new();
    let mut rest = reply.as_str();

    while let Some(start) = rest.find(MEMORY_OPEN) {
        visible.push_str(&rest[..start]);
        let body_start = start + MEMORY_OPEN.len();
        let (body, after) = match rest[body_start..].find(MEMORY_CLOSE) {
            Some(offset) => (
                &rest[body_start..body_start + offset],
                body_start + offset + MEMORY_CLOSE.len(),
            ),
            None => (&rest[body_start..], rest.len()),
        };

        for line in body.lines() {
            let note = clean_note(line);
            if !note.is_empty() && notes.len() < MAX_NOTES_PER_REPLY {
                notes.push(note);
            }
        }
        rest = &rest[after..];
    }

    visible.push_str(rest);
    let visible = visible.trim().to_string();
    if visible.is_empty() {
        ("Noted.".to_string(), notes)
    } else {
        (visible, notes)
    }
}

/// One memory note: trimmed, single-line, bounded.
fn clean_note(note: &str) -> String {
    let mut line = note.trim().trim_start_matches('-').trim().replace('\n', " ");
    while line.contains("  ") {
        line = line.replace("  ", " ");
    }
    if line.chars().count() > 300 {
        line = line.chars().take(300).collect();
        line.pop();
    }
    line
}

/// Separates the visible answer from the proposal block the model appends when
/// it designs a session. The block never reaches the athlete as raw text.
pub fn split_proposal(reply: String) -> (String, Option<WorkoutProposal>) {
    let Some(start) = reply.find(PROPOSAL_OPEN) else {
        return (reply, None);
    };

    let body_start = start + PROPOSAL_OPEN.len();
    let (json, after) = match reply[body_start..].find(PROPOSAL_CLOSE) {
        Some(offset) => (
            &reply[body_start..body_start + offset],
            body_start + offset + PROPOSAL_CLOSE.len(),
        ),
        None => (&reply[body_start..], reply.len()),
    };

    let mut visible = String::new();
    visible.push_str(reply[..start].trim_end());
    visible.push_str(reply[after..].trim_start());
    let mut visible = visible.trim().to_string();
    if visible.is_empty() {
        visible.push_str("Here is the session I put together.");
    }

    match serde_json::from_str::<WorkoutProposal>(json.trim()) {
        Ok(proposal) => (visible, Some(proposal)),
        Err(err) => {
            eprintln!("could not read the proposed workout: {err}");
            visible.push_str("\n\n");
            visible.push_str(UNREADABLE_PROPOSAL);
            (visible, None)
        }
    }
}

/// The visible answer and the model's reasoning share this budget, so it has
/// to leave room for both (1024 cut replies off after one heading).
const MAX_OUTPUT_TOKENS: u32 = 4096;

/// Thinking level for Gemini 3 models: `low` keeps latency and cost down.
/// `minimal` is not available on every Gemini 3 model, and earlier models
/// reject `thinkingConfig` outright, hence `None`.
fn thinking_level(model: &str) -> Option<&'static str> {
    if model.starts_with("gemini-3") {
        Some("low")
    } else {
        None
    }
}

/// How many earlier messages are replayed to the model, and how much text in
/// total. Beyond that the memory file carries the durable facts instead.
const MAX_HISTORY_MESSAGES: usize = 12;
const MAX_HISTORY_CHARS: usize = 6_000;

/// Request body for `generateContent`: the assistant's earlier turns and the
/// new question, oldest first.
fn request_body(
    system_prompt: &str,
    earlier_messages: &[Message],
    user_query: &str,
    thinking: Option<&str>,
) -> serde_json::Value {
    let mut generation = json!({
        "temperature": 0.7,
        "maxOutputTokens": MAX_OUTPUT_TOKENS,
    });
    if let Some(level) = thinking {
        generation["thinkingConfig"] = json!({ "thinkingLevel": level });
    }

    let mut contents = history_contents(earlier_messages);
    contents.push(json!({
        "role": "user",
        "parts": [{ "text": user_query }]
    }));

    json!({
        "systemInstruction": {
            "parts": [{ "text": system_prompt }]
        },
        "contents": contents,
        "generationConfig": generation,
    })
}

/// The last few messages as Gemini `contents`, trimmed by count and by size.
fn history_contents(earlier_messages: &[Message]) -> Vec<serde_json::Value> {
    let skip = earlier_messages.len().saturating_sub(MAX_HISTORY_MESSAGES);
    let mut recent: Vec<&Message> = earlier_messages[skip..].iter().collect();

    let mut total: usize = recent.iter().map(|message| message.content.chars().count()).sum();
    while total > MAX_HISTORY_CHARS && recent.len() > 1 {
        let dropped = recent.remove(0);
        total = total.saturating_sub(dropped.content.chars().count());
    }

    recent
        .into_iter()
        .map(|message| {
            json!({
                "role": message.role.gemini_name(),
                "parts": [{ "text": message.content }]
            })
        })
        .collect()
}

/// Sends one request and returns its status, headers and raw body.
async fn post_gemini(
    client: &reqwest::Client,
    url: &str,
    api_key: &str,
    body: &serde_json::Value,
) -> Result<(reqwest::StatusCode, reqwest::header::HeaderMap, String)> {
    let response = client
        .post(url)
        .header("x-goog-api-key", api_key)
        .json(body)
        .send()
        .await
        .map_err(|err| transient(format!("could not reach the Gemini API: {err}")))?;

    let status = response.status();
    let headers = response.headers().clone();
    let text = response
        .text()
        .await
        .context("could not read the Gemini response")?;
    Ok((status, headers, text))
}

/// A failure worth retrying, such as Gemini answering 503 under load. It is a
/// distinct type so the chat handler can offer a retry instead of showing a
/// dead end.
#[derive(Debug)]
struct TransientError(String);

impl std::fmt::Display for TransientError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for TransientError {}

fn transient(message: impl Into<String>) -> anyhow::Error {
    anyhow::Error::new(TransientError(message.into()))
}

/// Overload and gateway failures are temporary; a 4xx usually is not.
fn is_transient(status: reqwest::StatusCode) -> bool {
    status.is_server_error() || status == reqwest::StatusCode::REQUEST_TIMEOUT
}

/// `Retry-After` in seconds, when Gemini sends one.
fn retry_after(headers: &reqwest::header::HeaderMap) -> Option<u64> {
    headers
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.trim().parse().ok())
}

/// The key from the environment, trimmed; `None` when unset or blank.
fn api_key() -> Option<String> {
    std::env::var("GEMINI_API_KEY")
        .ok()
        .map(|key| key.trim().to_string())
        .filter(|key| !key.is_empty())
}

/// How many of the most recent workouts are sent to the model: roughly a week
/// or two of training without bloating the prompt.
const MAX_RECENT_ACTIVITIES: usize = 10;

/// Newest-first list of the workouts the model can actually talk about. Covers
/// the same 28-day window the dashboard fetch uses.
fn format_recent_activities(activities: &[Activity]) -> String {
    if activities.is_empty() {
        return "Recent workouts: none available for this period.".to_string();
    }

    let mut recent: Vec<&Activity> = activities.iter().collect();
    recent.sort_by(|a, b| b.start_date_local.cmp(&a.start_date_local));
    recent.truncate(MAX_RECENT_ACTIVITIES);

    let mut text =
        String::from("Recent workouts, newest first (the first entry is the last workout):");
    for activity in recent {
        text.push_str("\n- ");
        text.push_str(&describe_activity(activity));
    }
    text
}

/// One workout as `2026-11-29 ride "Sugarloaf": 2.0h, 78.4km, load 140, 231W, IF 0.82, HR 142`.
fn describe_activity(activity: &Activity) -> String {
    let date = activity
        .start_date_local
        .as_deref()
        .and_then(|stamp| stamp.get(..10))
        .unwrap_or("unknown date");
    // Strava hides the data itself, so a real recorded session arrives with no
    // type and no metrics. Name that explicitly: otherwise it reads as a manual
    // entry and the athlete is told their ride was never logged.
    if activity.is_strava_hidden() {
        return format!(
            "{date} Strava-synced session (recorded, but Strava's API policy withholds \
             type, duration, power, heart rate and load from intervals.icu)"
        );
    }

    let sport = activity.kind.as_deref().unwrap_or("activity").to_lowercase();

    let header = match activity.name.as_deref().map(str::trim).filter(|n| !n.is_empty()) {
        Some(name) => format!("{date} {sport} \"{}\"", truncate(name, 40)),
        None => format!("{date} {sport}"),
    };

    let mut details: Vec<String> = Vec::new();
    if let Some(seconds) = activity.moving_time.filter(|s| *s > 0.0) {
        details.push(format!("{:.1}h", seconds / 3600.0));
    }
    if let Some(metres) = activity.distance.filter(|m| *m > 0.0) {
        details.push(format!("{:.1}km", metres / 1000.0));
    }
    if let Some(load) = activity.icu_training_load.filter(|l| *l > 0.0) {
        details.push(format!("load {load:.0}"));
    }

    let watts = activity
        .normalized_watts
        .or(activity.average_watts)
        .filter(|w| *w > 0.0);
    if let Some(watts) = watts {
        details.push(format!("{watts:.0}W"));
    }
    // `icu_intensity` is a percentage of FTP, so 82 becomes IF 0.82.
    if let Some(intensity_pct) = activity.intensity_pct.filter(|i| *i > 0.0) {
        details.push(format!("IF {:.2}", intensity_pct / 100.0));
    }
    if let Some(hr) = activity.average_heartrate.filter(|h| *h > 0.0) {
        details.push(format!("HR {hr:.0}"));
    }
    // Without power, pace is the useful intensity number (swim per 100 m).
    if watts.is_none() {
        if let Some(speed) = activity.average_speed.filter(|s| *s > 0.1) {
            let swim = sport.contains("swim");
            let seconds = if swim { 100.0 / speed } else { 1000.0 / speed };
            let unit = if swim { "100m" } else { "km" };
            details.push(format!("{} /{unit}", format_pace(seconds)));
        }
    }

    if details.is_empty() {
        // Keep the entry so it still counts as the athlete's latest session;
        // the model is told not to skip over it.
        format!("{header}: no metrics recorded (manually logged or unrecorded session)")
    } else {
        format!("{header}: {}", details.join(", "))
    }
}

/// Text out of a Gemini reply. A reply stopped by the output token limit is
/// flagged, because it otherwise reads as the model simply going quiet.
fn extract_answer(parsed: GeminiResponse) -> Result<String> {
    let candidate = parsed
        .candidates
        .and_then(|candidates| candidates.into_iter().next())
        .ok_or_else(|| anyhow!("Gemini returned no candidates (the prompt may have been blocked)"))?;

    let truncated = candidate.finish_reason.as_deref() == Some("MAX_TOKENS");
    let mut answer = candidate
        .content
        .and_then(|content| content.parts)
        .map(|parts| {
            parts
                .into_iter()
                .filter_map(|part| part.text)
                .collect::<Vec<_>>()
                .join("")
        })
        .unwrap_or_default();

    if answer.trim().is_empty() {
        return Err(anyhow!(
            "Gemini returned no text (the prompt may have been blocked)"
        ));
    }
    if truncated {
        answer.push_str(
            "\n\n[The reply hit the output token limit and was cut off. \
             Ask for a shorter answer if you need the rest.]",
        );
    }
    Ok(answer)
}

/// `seconds` as `m:ss`, used for run and swim pace.
fn format_pace(seconds: f64) -> String {
    let total = seconds.round().max(0.0) as u64;
    format!("{}:{:02}", total / 60, total % 60)
}

fn truncate(text: &str, max: usize) -> String {
    let mut truncated: String = text.chars().take(max).collect();
    if text.chars().count() > max {
        truncated.push('…');
    }
    truncated
}

#[derive(Deserialize)]
struct GeminiResponse {
    candidates: Option<Vec<Candidate>>,
}

#[derive(Deserialize)]
struct Candidate {
    content: Option<GeminiContent>,
    #[serde(rename = "finishReason")]
    finish_reason: Option<String>,
}

#[derive(Deserialize)]
struct GeminiContent {
    parts: Option<Vec<GeminiPart>>,
}

#[derive(Deserialize)]
struct GeminiPart {
    text: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A handler with no key, so the prompt builders can be tested offline.
    fn test_handler() -> ChatHandler {
        ChatHandler {
            config: None,
            api_key: None,
            model: DEFAULT_MODEL.to_string(),
            quota: Arc::new(QuotaTracker::new(DEFAULT_MODEL.to_string(), false)),
        }
    }

    fn activity(date: &str, name: &str, kind: &str) -> Activity {
        Activity {
            start_date_local: Some(date.to_string()),
            name: Some(name.to_string()),
            kind: Some(kind.to_string()),
            moving_time: Some(7200.0),
            distance: Some(78_400.0),
            icu_training_load: Some(140.0),
            average_watts: Some(205.0),
            normalized_watts: Some(231.0),
            average_heartrate: Some(142.0),
            average_speed: Some(10.9),
            intensity_pct: Some(82.0),
            source: None,
            note: None,
            ..Default::default()
        }
    }

    #[test]
    fn ride_lines_carry_power_heart_rate_and_load() {
        let line = describe_activity(&activity("2026-11-29T08:00:00", "Sugarloaf", "Ride"));
        assert!(line.starts_with("2026-11-29 ride \"Sugarloaf\""), "{line}");
        assert!(line.contains("2.0h"), "{line}");
        assert!(line.contains("78.4km"), "{line}");
        assert!(line.contains("load 140"), "{line}");
        assert!(line.contains("231W"), "{line}");
        assert!(line.contains("IF 0.82"), "{line}");
        assert!(line.contains("HR 142"), "{line}");
        // Power is present, so pace is not reported for rides.
        assert!(!line.contains("/km"), "{line}");
    }

    #[test]
    fn runs_fall_back_to_pace_when_there_is_no_power() {
        let mut run = activity("2026-11-28T07:00:00", "Easy run", "Run");
        run.average_watts = None;
        run.normalized_watts = None;
        run.average_speed = Some(3.125); // 5:20 per km
        let line = describe_activity(&run);
        assert!(line.contains("5:20 /km"), "{line}");
    }

    #[test]
    fn only_the_ten_most_recent_workouts_are_sent() {
        let activities: Vec<Activity> = (0..12)
            .map(|i| {
                activity(
                    &format!("2026-11-{:02}T07:00:00", i + 1),
                    &format!("Session {i}"),
                    "Run",
                )
            })
            .collect();
        let text = format_recent_activities(&activities);
        assert_eq!(text.lines().count(), MAX_RECENT_ACTIVITIES + 1);
        assert!(text.lines().nth(1).unwrap().contains("2026-11-12"));
        assert!(!text.contains("2026-11-01"), "{text}");
        assert!(!text.contains("2026-11-02"), "{text}");
    }

    #[test]
    fn missing_activity_fields_do_not_panic() {
        let bare = Activity {
            start_date_local: None,
            name: None,
            kind: None,
            moving_time: None,
            distance: None,
            icu_training_load: None,
            average_watts: None,
            normalized_watts: None,
            average_heartrate: None,
            average_speed: None,
            intensity_pct: None,
            source: None,
            note: None,
            ..Default::default()
        };
        assert_eq!(
            describe_activity(&bare),
            "unknown date activity: no metrics recorded (manually logged or unrecorded session)"
        );
    }

    #[test]
    fn manual_entry_without_metrics_is_kept_and_labelled() {
        let mut manual = activity("2026-12-04T18:00:00", "Evening strength", "Workout");
        manual.moving_time = None;
        manual.distance = None;
        manual.icu_training_load = None;
        manual.average_watts = None;
        manual.normalized_watts = None;
        manual.average_heartrate = None;
        manual.average_speed = None;
        manual.intensity_pct = None;

        let line = describe_activity(&manual);
        assert!(line.starts_with("2026-12-04 workout \"Evening strength\""), "{line}");
        assert!(line.contains("no metrics recorded"), "{line}");
    }

    #[test]
    fn the_workout_list_says_which_entry_is_the_latest() {
        let activities = vec![
            activity("2026-12-03T07:00:00", "Sherbrooke Running", "Run"),
            activity("2026-12-04T18:00:00", "Evening strength", "Workout"),
        ];
        let text = format_recent_activities(&activities);
        assert!(text.contains("the first entry is the last workout"), "{text}");
        assert!(text.lines().nth(1).unwrap().contains("2026-12-04"), "{text}");
    }

    #[test]
    fn truncated_replies_are_flagged_as_cut_off() {
        let parsed: GeminiResponse = serde_json::from_str(
            r#"{"candidates":[{"content":{"parts":[{"text":"Workout Breakdown:"}]},"finishReason":"MAX_TOKENS"}]}"#,
        )
        .unwrap();
        let answer = extract_answer(parsed).unwrap();
        assert!(answer.starts_with("Workout Breakdown:"), "{answer}");
        assert!(answer.contains("token limit"), "{answer}");
    }

    #[test]
    fn gemini_three_requests_ask_for_low_thinking() {
        let body = request_body("sys", &[], "q", thinking_level(DEFAULT_MODEL));
        assert_eq!(
            body["generationConfig"]["thinkingConfig"]["thinkingLevel"],
            "low"
        );
        assert_eq!(
            body["generationConfig"]["maxOutputTokens"],
            MAX_OUTPUT_TOKENS
        );
    }

    #[test]
    fn earlier_models_do_not_get_a_thinking_config() {
        let body = request_body("sys", &[], "q", thinking_level("gemini-2.5-flash"));
        assert!(body["generationConfig"].get("thinkingConfig").is_none());
    }

    #[test]
    fn complete_replies_are_returned_unchanged() {
        let parsed: GeminiResponse = serde_json::from_str(
            r#"{"candidates":[{"content":{"parts":[{"text":"Nice ride."}]},"finishReason":"STOP"}]}"#,
        )
        .unwrap();
        assert_eq!(extract_answer(parsed).unwrap(), "Nice ride.");
    }

    #[test]
    fn the_prompt_points_at_the_newest_workout() {
        let handler = test_handler();
        let activities = vec![activity(
            "2026-12-03T07:00:00",
            "Sherbrooke Running",
            "Run",
        )];
        let prompt = handler.build_system_prompt(None, &activities, &[], "");
        assert!(prompt.contains("most recent workout"), "{prompt}");
        assert!(prompt.contains("never push the athlete"), "{prompt}");
    }

    #[test]
    fn the_prompt_writes_swim_workouts_by_distance() {
        let handler = test_handler();
        let prompt = handler.build_system_prompt(None, &[], &[], "");

        assert!(prompt.contains("by distance, not duration"), "{prompt}");
        assert!(prompt.contains("Drills 4x"), "{prompt}");
        assert!(prompt.contains("300mtr Z2 Pace steady"), "{prompt}");
        assert!(prompt.contains("100mtr Z1 Pace easy"), "{prompt}");
    }

    #[test]
    fn the_swim_example_in_the_prompt_is_a_valid_proposal() {
        let start = SCHEDULING
            .match_indices(PROPOSAL_OPEN)
            .nth(1)
            .expect("the swim example is the second proposal block")
            .0;
        let json = &SCHEDULING[start + PROPOSAL_OPEN.len()..];
        let json = &json[..json.find(PROPOSAL_CLOSE).unwrap()];
        let proposal: WorkoutProposal = serde_json::from_str(json).unwrap();

        assert_eq!(proposal.kind, "Swim");
        assert_eq!(proposal.duration_min, Some(60));
        assert!(proposal.description.starts_with("Warmup\n- 200mtr Z1 Pace easy"));
        assert!(proposal.description.contains("\n\nDrills 4x\n- 50mtr Z1 Pace drill"));
        assert!(proposal.description.contains("Main Set 3x"));
    }

    #[test]
    fn the_prompt_writes_run_workouts_by_duration_and_heart_rate() {
        let handler = test_handler();
        let prompt = handler.build_system_prompt(None, &[], &[], "");

        assert!(
            prompt.contains("Run sessions are written by duration with heart-rate targets"),
            "{prompt}"
        );
        assert!(prompt.contains("35m Z2 HR relaxed aerobic"), "{prompt}");
        assert!(prompt.contains("5m Z1 HR easy"), "{prompt}");
    }

    #[test]
    fn the_run_example_in_the_prompt_is_a_valid_proposal() {
        let start = SCHEDULING
            .match_indices(PROPOSAL_OPEN)
            .nth(2)
            .expect("the run example is the third proposal block")
            .0;
        let json = &SCHEDULING[start + PROPOSAL_OPEN.len()..];
        let json = &json[..json.find(PROPOSAL_CLOSE).unwrap()];
        let proposal: WorkoutProposal = serde_json::from_str(json).unwrap();

        assert_eq!(proposal.kind, "Run");
        assert_eq!(proposal.duration_min, Some(45));
        assert!(proposal.description.starts_with("Warmup\n- 5m Z1 HR easy"));
        assert!(proposal.description.contains("\n\nMain Set\n- 35m Z2 HR relaxed aerobic"));
        assert!(proposal.description.ends_with("Cooldown\n- 5m Z1 HR easy"));
    }

    #[test]
    fn the_prompt_breaks_the_week_down_by_sport() {
        use crate::summary::{Recovery, Sport, SportTotals, WeekSummary};

        let handler = test_handler();

        let mut by_sport = std::collections::BTreeMap::new();
        by_sport.insert(
            Sport::Bike,
            SportTotals {
                sessions: 1,
                hours: 1.5,
                load: 90.0,
                distance_km: 42.0,
            },
        );
        let summary = Summary {
            as_of: chrono::NaiveDate::from_ymd_opt(2026, 12, 5).unwrap(),
            fitness: None,
            recovery: Recovery::default(),
            weeks: vec![WeekSummary {
                week_start: chrono::NaiveDate::from_ymd_opt(2026, 12, 1).unwrap(),
                partial: false,
                by_sport,
                total_hours: 1.5,
                total_load: 90.0,
            }],
        };
        let readiness = Readiness {
            as_of: summary.as_of,
            verdict: Verdict::Go,
            signals: Vec::new(),
        };

        let prompt = handler.build_system_prompt(Some((summary, readiness)), &[], &[], "");
        assert!(prompt.contains("bike 1 sessions"), "{prompt}");
        assert!(prompt.contains("1.5h"), "{prompt}");
        assert!(prompt.contains("by sport"), "{prompt}");
    }

    /// The exact shape intervals.icu returns for a Strava-sourced activity:
    /// no type, no metrics, only a date, a source and a note.
    const STRAVA_STUB: &str = r#"{
        "id": "12847086233",
        "icu_athlete_id": "i12345",
        "start_date_local": "2026-12-04T18:53:20",
        "source": "STRAVA",
        "_note": "STRAVA activities are not available via the API"
    }"#;

    #[test]
    fn a_strava_stub_is_not_reported_as_a_manual_entry() {
        let stub: Activity = serde_json::from_str(STRAVA_STUB).unwrap();
        assert!(stub.is_strava_hidden());

        let line = describe_activity(&stub);
        assert!(line.starts_with("2026-12-04 Strava-synced session"), "{line}");
        assert!(line.contains("Strava's API policy"), "{line}");
        assert!(!line.contains("no metrics recorded"), "{line}");
    }

    #[test]
    fn the_prompt_explains_strava_sessions_instead_of_missing_data() {
        let handler = test_handler();
        let stub: Activity = serde_json::from_str(STRAVA_STUB).unwrap();
        let prompt = handler.build_system_prompt(None, &[stub], &[], "");
        assert!(prompt.contains("Strava-synced session"), "{prompt}");
        assert!(prompt.contains("never a manual entry"), "{prompt}");
        assert!(prompt.contains("connecting the device"), "{prompt}");
    }

    #[test]
    fn a_proposal_block_is_split_off_the_visible_reply() {
        let reply = concat!(
            "Here is a 90 minute endurance ride for tomorrow.\n\n",
            "[tricoach-workout]{\"date\":\"2026-12-06\",\"type\":\"VirtualRide\",",
            "\"name\":\"Endurance 90\",\"duration_min\":90,",
            "\"description\":\"- 90m 70%\"}[/tricoach-workout]"
        );

        let (visible, proposal) = split_proposal(reply.to_string());
        assert_eq!(visible, "Here is a 90 minute endurance ride for tomorrow.");

        let proposal = proposal.expect("proposal should parse");
        assert_eq!(proposal.date.to_string(), "2026-12-06");
        assert_eq!(proposal.kind, "VirtualRide");
        assert_eq!(proposal.duration_min, Some(90));
        assert_eq!(proposal.description, "- 90m 70%");
    }

    #[test]
    fn a_reply_without_a_proposal_is_unchanged() {
        let reply = "Your readiness looks fine. Go easy today.";
        let (visible, proposal) = split_proposal(reply.to_string());
        assert_eq!(visible, reply);
        assert!(proposal.is_none());
    }

    #[test]
    fn an_unreadable_proposal_is_flagged_instead_of_shown_raw() {
        let reply = "Plan for Saturday.\n[tricoach-workout]{not json}[/tricoach-workout]";
        let (visible, proposal) = split_proposal(reply.to_string());
        assert!(proposal.is_none());
        assert!(visible.starts_with("Plan for Saturday."), "{visible}");
        assert!(visible.contains("could not be read"), "{visible}");
        assert!(!visible.contains("tricoach-workout"), "{visible}");
    }

    #[test]
    fn the_prompt_carries_todays_date_and_the_proposal_rules() {
        let handler = test_handler();
        let prompt = handler.build_system_prompt(None, &[], &[], "");
        assert!(prompt.contains("Today is "), "{prompt}");
        assert!(prompt.contains("[tricoach-workout]"), "{prompt}");
        assert!(prompt.contains("Only propose a date of today or later"), "{prompt}");
    }

    #[test]
    fn activities_from_other_sources_keep_their_metrics() {
        let garmin: Activity = serde_json::from_str(
            r#"{"start_date_local":"2026-12-04T08:00:00","type":"VirtualRide",
                "name":"Zwift race","moving_time":3600,"distance":35000,
                "icu_training_load":80,"source":"GARMIN_CONNECT"}"#,
        )
        .unwrap();
        assert!(!garmin.is_strava_hidden());
        let line = describe_activity(&garmin);
        assert!(line.contains("virtualride"), "{line}");
        assert!(line.contains("1.0h"), "{line}");
    }

    fn stored(role: crate::history::Role, content: &str) -> Message {
        Message {
            role,
            content: content.into(),
            at: chrono::Utc::now(),
            proposal: None,
        }
    }

    #[test]
    fn earlier_messages_are_sent_as_gemini_turns() {
        use crate::history::Role;

        let body = request_body(
            "sys",
            &[
                stored(Role::User, "My FTP is 250W"),
                stored(Role::Assistant, "Noted."),
            ],
            "What zones should I ride?",
            None,
        );

        let contents = body["contents"].as_array().unwrap();
        assert_eq!(contents.len(), 3);
        assert_eq!(contents[0]["role"], "user");
        assert_eq!(contents[0]["parts"][0]["text"], "My FTP is 250W");
        assert_eq!(contents[1]["role"], "model");
        assert_eq!(contents[1]["parts"][0]["text"], "Noted.");
        assert_eq!(contents[2]["role"], "user");
        assert_eq!(contents[2]["parts"][0]["text"], "What zones should I ride?");
    }

    #[test]
    fn the_history_window_keeps_the_newest_messages() {
        use crate::history::Role;

        let history: Vec<Message> = (0..20)
            .map(|i| stored(Role::User, &format!("message {i}")))
            .collect();
        let contents = history_contents(&history);

        assert_eq!(contents.len(), MAX_HISTORY_MESSAGES);
        assert_eq!(contents[0]["parts"][0]["text"], "message 8");
        assert_eq!(contents[contents.len() - 1]["parts"][0]["text"], "message 19");
    }

    #[test]
    fn oversized_history_is_trimmed_by_characters() {
        use crate::history::Role;

        let long = "x".repeat(MAX_HISTORY_CHARS / 2 + 100);
        let history = vec![
            stored(Role::User, &long),
            stored(Role::Assistant, &long),
            stored(Role::User, "newest question"),
        ];
        let contents = history_contents(&history);

        assert!(contents.len() < 3, "{contents:?}");
        assert_eq!(contents.last().unwrap()["parts"][0]["text"], "newest question");
    }

    #[test]
    fn memory_notes_are_split_off_the_visible_reply() {
        let reply = concat!(
            "Nice work on the swim.\n\n",
            "[tricoach-memory]FTP is 250W\n",
            "Prefers long rides on Saturday[/tricoach-memory]"
        );
        let (visible, notes) = split_memory(reply.to_string());

        assert_eq!(visible, "Nice work on the swim.");
        assert_eq!(notes, vec!["FTP is 250W", "Prefers long rides on Saturday"]);
    }

    #[test]
    fn a_reply_without_memory_is_unchanged() {
        let reply = "Go easy today.";
        let (visible, notes) = split_memory(reply.to_string());
        assert_eq!(visible, reply);
        assert!(notes.is_empty());
    }

    #[test]
    fn an_unclosed_memory_block_never_reaches_the_athlete() {
        let reply = "Recovery first.\n[tricoach-memory]Sleep under 7h this week";
        let (visible, notes) = split_memory(reply.to_string());
        assert_eq!(visible, "Recovery first.");
        assert_eq!(notes, vec!["Sleep under 7h this week"]);
        assert!(!visible.contains("tricoach-memory"), "{visible}");
    }

    #[test]
    fn memory_and_earlier_messages_reach_the_system_prompt() {
        let handler = test_handler();
        let prompt = handler.build_system_prompt(
            None,
            &[],
            &[stored(crate::history::Role::User, "My race is Ironman Canada")],
            "- 2026-12-01: Comfortable on the bike at 230W",
        );

        // The earlier message itself travels as a Gemini turn (tested above),
        // so the prompt only has to point at it.
        assert!(prompt.contains("Comfortable on the bike at 230W"), "{prompt}");
        assert!(prompt.contains("tricoach-memory"), "{prompt}");
        assert!(prompt.contains("earlier messages of this conversation"), "{prompt}");
    }

    #[test]
    fn an_empty_memory_says_so_instead_of_inventing_notes() {
        let handler = test_handler();
        let prompt = handler.build_system_prompt(None, &[], &[], "");
        assert!(prompt.contains("Coach memory: empty"), "{prompt}");
        assert!(prompt.contains("This is the first message"), "{prompt}");
    }
}
