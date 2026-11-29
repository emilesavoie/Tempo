//! Chat module for AI-powered workout analysis and plan creation
//! 
//! This module handles streaming chat responses powered by an LLM (or placeholder).
//! It can optionally enrich responses with intervals.icu data.

use anyhow::{bail, Context, Result};
use serde::Serialize;
use std::sync::Arc;
use tokio::sync::mpsc;
use tower_http::services::{ServeDir, ServeFile};

use crate::client::IntervalsClient;
use crate::config::Config;
use crate::summary::Summary;
use crate::readiness::Readiness;

/// A single chat message (user query or AI response)
#[derive(Debug)]
pub struct ChatMessage {
    pub role: String, // "user" or "assistant"
    pub content: String,
}

impl Serialize for ChatMessage {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(None)?;
        map.serialize_entry("role", &self.role)?;
        map.serialize_entry("content", &self.content)?;
        map.end()
    }
}

/// Chat stream response type for SSE (Server-Sent Events)
#[derive(Debug)]
pub struct ChatStreamResponse<'a> {
    pub event_type: &'a str, // "message" or "data"
    pub content: &'a str,
}

impl<'a> Serialize for ChatStreamResponse<'a> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        use serde::ser::SerializeMap;
        let mut map = serializer.serialize_map(Some(2))?;
        map.serialize_entry("event", self.event_type)?;
        map.serialize_entry("data", self.content)?;
        map.end()
    }
}

/// Simple streaming chat handler using SSE format
/// 
/// This uses a simple placeholder for now - in production, you'd integrate
/// with an LLM API like OpenAI, Anthropic, or directly stream from your preferred model.
pub struct ChatHandler {
    client: Option<IntervalsClient>,
    config: Option<Config>,
}

impl ChatHandler {
    pub fn new(client: IntervalsClient, config: Config) -> Self {
        Self {
            client: Some(client),
            config: Some(config),
        }
    }

    pub fn without_api_access() -> Self {
        Self {
            client: None,
            config: None,
        }
    }

    /// Handle a streaming chat request with SSE
    /// 
    /// Returns (sender, receiver) for the response stream.
    pub async fn handle_streaming(
        &self,
        user_query: String,
        dashboard_data: Option<(Summary, Readiness)>,
    ) -> Result<mpsc::Sender<String>> {
        let (tx, rx) = mpsc::channel::<String>(32);

        // Build the system prompt based on context
        let system_prompt = self.build_system_prompt(dashboard_data)?;

        // Simulate streaming response (in production, this would be actual LLM streaming)
        self.stream_response(&user_query, &system_prompt, tx).await?;

        Ok(tx)
    }

    fn build_system_prompt(
        &self,
        dashboard_data: Option<(Summary, Readiness)>,
    ) -> Result<String> {
        let data = match &dashboard_data {
            Some((summary, readiness)) => {
                let fitness = summary.fitness.as_ref().map(|f| format!(
                    "Fitness: CTL={:.1}, ATL={:.1}, TSB={:.1}", 
                    f.ctl, f.atl, f.tsb
                )).unwrap_or_default();
                
                let weeks_text = summary
                    .weeks
                    .iter()
                    .take(3)
                    .map(|w| format!("Week of {}: {}h total", 
                        w.week_start.to_string(), w.total_hours))
                    .collect::<Vec<_>>()
                    .join(", ");

                let readiness_text = match readiness.verdict.as_str() {
                    "go" => "Readiness: GO - Ready to train".to_string(),
                    "caution" => "Readiness: CAUTION - Consider light training or recovery".to_string(),
                    "rest" => "Readiness: REST - Focus on recovery".to_string(),
                    _ => "Readiness: Unknown".to_string(),
                };

                format!(
                    "Context Data:\n{}",
                    &fitness
                        .as_str()
                        .or("")
                        .into_iter()
                        .chain([weeks_text, readiness_text].iter())
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join("\n")
                )
            }
            None => "Context Data: Use available training history and best guesses. Don't invent data.".to_string(),
        };

        Ok(format!(
            "You are Tempo AI - a triathlon training coach assistant.\n{}\n\nYour role:\n- Analyze workouts and suggest improvements\n- Create training plans based on phases (base, build, peak, taper)\n- Provide feedback on intensity, volume, and recovery\n- Suggest adjustments based on readiness signals\n\nUse the provided context when available. Be concise but helpful.",
            data
        ))
    }

    async fn stream_response(
        &self,
        query: &str,
        system_prompt: &str,
        mut tx: mpsc::Sender<String>,
    ) -> Result<()> {
        // Combine system and user prompt
        let full_prompt = format!("{system_prompt}\n\nUser: {query}");

        // Placeholder response generation - in production, integrate with actual LLM
        // For now, we'll generate a deterministic response based on the query
        let response = self.generate_placeholder_response(&full_prompt);

        // Stream the response character by character to simulate streaming
        for chunk in response.chunks(50) {
            if tx.send(chunk.to_string()).await.is_err() {
                break;
            }
            tokio::time::sleep(tokio::time::Duration::from_millis(20)).await;
        }

        Ok(())
    }

    fn generate_placeholder_response(&self, prompt: &str) -> String {
        // Simple keyword-based response generation for demonstration
        let query_lower = prompt.to_lowercase();

        if query_lower.contains("plan") || query_lower.contains("weeks") {
            self.plan_suggestion().to_string()
        } else if query_lower.contains("workout") || query_lower.contains("session") {
            self.workout_analysis().to_string()
        } else if query_lower.contains("recovery") || query_lower.contains("rest") {
            self.recovery_advice().to_string()
        } else if query_lower.contains("swim") || query_lower.contains("cycle") || query_lower.contains("run") {
            self.sport_specific_advice(prompt).to_string()
        } else {
            self.general_response().to_string()
        }
    }

    fn plan_suggestion(&self) -> String {
        "Based on your training phases, here are some suggestions:\n\n"
            .to_string()
            .repeat(2) // Placeholder expansion
            .trim()
            .to_string() + "\n\n- Focus on phase-appropriate workloads\n- Ensure 4-week cycles follow the recovery pattern\n- Taper weeks should reduce to 60% and 40%\n\nWhat specific week would you like help with?"
    }

    fn workout_analysis(&self) -> String {
        "I'd be happy to analyze your workout! Please provide:\n\n"
            .to_string()
            .repeat(2) + "\n- Activity type (swim, cycle, run)\n- Duration and intensity\n- Key metrics (power, pace, heart rate)\n- Your goals for this session\n\nFor example: '3hr cycling brick at 75% FTP with 1x10 min intervals at 105%'"
    }

    fn recovery_advice(&self) -> String {
        "Recovery is crucial for progress. Consider:\n\n"
            .to_string()
            .repeat(2) + "\n- Sleep quality (aim for 7-9 hours)\n- Nutrition timing post-workout\n- Active recovery on easy days\n- When to take complete rest days\n\nYour readiness data will help determine the right balance."
    }

    fn sport_specific_advice(&self, prompt: &str) -> String {
        let query = prompt.to_lowercase();
        
        if query.contains("swim") {
            "Swimming Focus:\n- Technique drills before intervals\n- Core engagement for efficiency\n- Turn optimization\n- Open water navigation skills"
        } else if query.contains("cycle") {
            "Cycling Focus:\n- Form check: hip-to-elbow alignment\n- Cadence vs. resistance balance\n- Hill work and power development\n- Brick session preparation after swimming"
        } else if query.contains("run") {
            "Running Focus:\n- Run-walk recovery integration\n- Stride frequency monitoring\n- Cadence adjustments\n- Hill repeats for fitness"
        } else {
            "Multi-sport Training:\n- Balance all disciplines evenly\n- Don't neglect weak areas\n- Race-specific skills training\n- Recovery prioritization between sessions"
        }
    }

    fn general_response(&self) -> String {
        "I'm here to help with your triathlon training! I can assist with:\n\n"
            .to_string()
            .repeat(2) + "\n1. Creating weekly training plans\n2. Analyzing workout quality and intensity\n3. Adjusting based on readiness signals\n4. Suggesting recovery strategies\n5. Race-specific periodization\n6. Addressing common triathlon questions\n\nWhat would you like to work on today?"
    }
}
