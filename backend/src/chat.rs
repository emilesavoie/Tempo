//! Chat module for AI-powered workout analysis and plan creation.
//!
//! Replies come from the Gemini API when `GEMINI_API_KEY` is set. The model can
//! be overridden with `GEMINI_MODEL` (defaults to `gemini-3.8-flash`). Without
//! a key the handler explains how to configure it instead of inventing an
//! answer.

use std::time::Duration;

use anyhow::{anyhow, Context, Result};
use chrono::Local;
use serde::Deserialize;
use serde_json::json;
use tokio::sync::mpsc;

use crate::config::Config;
use crate::planner;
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
}

impl ChatHandler {
    pub fn new(config: Option<Config>) -> Self {
        let api_key = std::env::var("GEMINI_API_KEY")
            .ok()
            .map(|key| key.trim().to_string())
            .filter(|key| !key.is_empty());
        let model = std::env::var("GEMINI_MODEL")
            .ok()
            .map(|model| model.trim().to_string())
            .filter(|model| !model.is_empty())
            .unwrap_or_else(|| DEFAULT_MODEL.to_string());

        Self {
            config,
            api_key,
            model,
        }
    }

    /// Produce the reply for `user_query`, enriched with whatever training
    /// context is available. Errors are reported in-band so the chat UI can
    /// show them as an assistant message.
    pub async fn handle_streaming(
        &self,
        user_query: String,
        dashboard_data: Option<(Summary, Readiness)>,
    ) -> Result<mpsc::Receiver<String>> {
        let (tx, rx) = mpsc::channel::<String>(32);
        let system_prompt = self.build_system_prompt(dashboard_data);

        let reply = match &self.api_key {
            Some(api_key) => match self
                .call_gemini(api_key, &system_prompt, &user_query)
                .await
            {
                Ok(text) if !text.trim().is_empty() => text,
                Ok(_) => "The AI Coach returned an empty response. Try rephrasing your question."
                    .to_string(),
                Err(err) => format!("The AI Coach request failed: {err:#}"),
            },
            None => "AI Coach isn't configured yet. Set GEMINI_API_KEY in the backend \
                     environment and restart it, then try again."
                .to_string(),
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

        Ok(rx)
    }

    /// Single-turn call to the Gemini `generateContent` endpoint.
    async fn call_gemini(
        &self,
        api_key: &str,
        system_prompt: &str,
        user_query: &str,
    ) -> Result<String> {
        let url = format!("{GEMINI_ENDPOINT}/{}:generateContent", self.model);
        let body = json!({
            "systemInstruction": {
                "parts": [{ "text": system_prompt }]
            },
            "contents": [{
                "role": "user",
                "parts": [{ "text": user_query }]
            }],
            "generationConfig": {
                "temperature": 0.7,
                "maxOutputTokens": 1024
            }
        });

        let client = reqwest::Client::builder()
            .timeout(Duration::from_secs(60))
            .build()
            .context("could not build the HTTP client")?;

        let response = client
            .post(&url)
            .header("x-goog-api-key", api_key)
            .json(&body)
            .send()
            .await
            .context("could not reach the Gemini API")?;

        let status = response.status();
        let text = response
            .text()
            .await
            .context("could not read the Gemini response")?;

        if !status.is_success() {
            return Err(anyhow!(
                "Gemini returned {status}: {}",
                truncate(&text, 300)
            ));
        }

        let parsed: GeminiResponse =
            serde_json::from_str(&text).context("Gemini returned an unexpected response shape")?;

        parsed
            .candidates
            .and_then(|candidates| candidates.into_iter().next())
            .and_then(|candidate| candidate.content)
            .and_then(|content| content.parts)
            .map(|parts| {
                parts
                    .into_iter()
                    .filter_map(|part| part.text)
                    .collect::<Vec<_>>()
                    .join("")
            })
            .filter(|answer| !answer.trim().is_empty())
            .ok_or_else(|| anyhow!("Gemini returned no text (the prompt may have been blocked)"))
    }

    fn build_system_prompt(&self, dashboard_data: Option<(Summary, Readiness)>) -> String {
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

                let weeks_text = summary
                    .weeks
                    .iter()
                    .take(3)
                    .map(|w| format!("Week of {}: {}h total", w.week_start, w.total_hours))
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

        format!(
            "You are Tempo AI - a triathlon training coach assistant.\n{training}\n{data}\n\n\
             Your role:\n\
             - Analyze workouts and suggest improvements\n\
             - Create training plans based on phases (base, build, peak, taper)\n\
             - Provide feedback on intensity, volume, and recovery\n\
             - Suggest adjustments based on readiness signals\n\n\
             Use the provided context when available. Be concise but helpful. \
             Keep answers in plain text (no markdown tables)."
        )
    }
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
}

#[derive(Deserialize)]
struct GeminiContent {
    parts: Option<Vec<GeminiPart>>,
}

#[derive(Deserialize)]
struct GeminiPart {
    text: Option<String>,
}
