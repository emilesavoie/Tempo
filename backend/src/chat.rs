//! Chat module for AI-powered workout analysis and plan creation
//! 
//! This module handles streaming chat responses powered by an LLM (or placeholder).
//! It can optionally enrich responses with intervals.icu data.

use anyhow::Result;
use chrono::Local;
use serde::Serialize;
use tokio::sync::mpsc;

use crate::config::Config;
use crate::planner;
use crate::readiness::{Readiness, Verdict};
use crate::summary::Summary;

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

/// Simple streaming chat handler using SSE format
pub struct ChatHandler {
    /// `None` until a race and hours schedule have been configured. Nothing is
    /// assumed in that case; the model is told not to invent a race or volume.
    config: Option<Config>,
}

impl ChatHandler {
    pub fn new(config: Option<Config>) -> Self {
        Self { config }
    }

    /// Handle a streaming chat request with SSE
    pub async fn handle_streaming(
        &self,
        user_query: String,
        dashboard_data: Option<(Summary, Readiness)>,
    ) -> Result<mpsc::Receiver<String>> {
        let (tx, rx) = mpsc::channel::<String>(32);

        // Build the system prompt based on context
        let system_prompt = self.build_system_prompt(dashboard_data)?;

        // Simulate streaming response (in production, this would be actual LLM streaming)
        let response = self.generate_placeholder_response(&system_prompt, &user_query);
        
        let mut chars: Vec<char> = response.chars().collect();
        let chunk_size = 50;
        
        for i in (0..chars.len()).step_by(chunk_size) {
            let end = (i + chunk_size).min(chars.len());
            let chunk: String = chars[i..end].iter().collect();
            
            if !chunk.is_empty() {
                tx.send(chunk.clone()).await?;
            }
        }

        Ok(rx)
    }

    fn build_system_prompt(
        &self,
        dashboard_data: Option<(Summary, Readiness)>,
    ) -> Result<String> {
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

                let verdict_str = match readiness.verdict {
                    Verdict::Go => "GO",
                    Verdict::Easy => "EASY DAY",
                    Verdict::Rest => "REST",
                    Verdict::NoData => "NO DATA",
                };

                format!(
                    "Context Data:\nFitness:{}\n{}\n{}",
                    if !fitness.is_empty() { &fitness } else { "" },
                    weeks_text,
                    verdict_str
                )
            }
            None => "Context Data: Use available training history and best guesses. Don't invent data.".to_string(),
        };

        Ok(format!(
            "You are Tempo AI - a triathlon training coach assistant.\n{training}\n{data}\n\nYour role:\n- Analyze workouts and suggest improvements\n- Create training plans based on phases (base, build, peak, taper)\n- Provide feedback on intensity, volume, and recovery\n- Suggest adjustments based on readiness signals\n\nUse the provided context when available. Be concise but helpful."
        ))
    }

    fn generate_placeholder_response(&self, system_prompt: &str, user_query: &str) -> String {
        let query_lower = user_query.to_lowercase();

        if query_lower.contains("plan") || query_lower.contains("weeks") {
            self.plan_suggestion().to_string()
        } else if query_lower.contains("workout") || query_lower.contains("session") {
            self.workout_analysis().to_string()
        } else if query_lower.contains("recovery") || query_lower.contains("rest") {
            self.recovery_advice().to_string()
        } else if query_lower.contains("swim") {
            self.swim_advice().to_string()
        } else if query_lower.contains("cycle") || query_lower.contains("ride") {
            self.cycle_advice().to_string()
        } else if query_lower.contains("run") {
            self.run_advice().to_string()
        } else {
            self.general_response().to_string()
        }
    }

    fn plan_suggestion(&self) -> String {
        "Based on your training phases, here are some suggestions:\n\n"
            .to_string()
            .repeat(2) 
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

    fn swim_advice(&self) -> String {
        "Swimming Focus:\n- Technique drills before intervals\n- Core engagement for efficiency\n- Turn optimization\n- Open water navigation skills"
            .to_string()
    }

    fn cycle_advice(&self) -> String {
        "Cycling Focus:\n- Form check: hip-to-elbow alignment\n- Cadence vs. resistance balance\n- Hill work and power development\n- Brick session preparation after swimming"
            .to_string()
    }

    fn run_advice(&self) -> String {
        "Running Focus:\n- Run-walk recovery integration\n- Stride frequency monitoring\n- Cadence adjustments\n- Hill repeats for fitness"
            .to_string()
    }

    fn general_response(&self) -> String {
        "I'm here to help with your triathlon training! I can assist with:\n\n"
            .to_string()
            .repeat(2) + "\n1. Creating weekly training plans\n2. Analyzing workout quality and intensity\n3. Adjusting based on readiness signals\n4. Suggesting recovery strategies\n5. Race-specific periodization\n6. Addressing common triathlon questions\n\nWhat would you like to work on today?"
    }
}
