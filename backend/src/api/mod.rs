use std::path::PathBuf;
use std::sync::Arc;

use axum::{
    extract::{Query, State},
    http::{header, Method, StatusCode},
    routing::{get, post},
    Json, Router,
};
use chrono::{Duration, Local, NaiveDate};
use serde::{Deserialize, Serialize};

use crate::{
    client::IntervalsClient,
    chat::ChatHandler,
    readiness::{self, Readiness, Thresholds, Verdict},
    summary::{self, Summary},
    config::Config,
};

#[derive(Serialize)]
struct HealthResponse {
    status: String,
}

struct AppState {
    client: IntervalsClient,
}

#[derive(Deserialize)]
struct DashboardQuery {
    days: Option<i64>,
}

#[derive(Deserialize)]
struct ChatRequest {
    query: String,
}

#[derive(Serialize)]
struct DashboardResponse {
    as_of: NaiveDate,
    summary: Summary,
    readiness: Readiness,
}

async fn health(State(_state): State<Arc<AppState>>) -> Json<HealthResponse> {
    Json(HealthResponse { status: "ok".into() })
}

/// Handle streaming chat requests with SSE format
async fn handle_chat_stream(
    State(state): State<Arc<AppState>>,
    Json(request): Json<ChatRequest>,
) -> String {
    // Try to load config for richer responses
    let config_path = PathBuf::from("/home/user/Tempo/tricoach.toml");
    let config = match Config::load(&config_path) {
        Ok(c) => c,
        Err(_) => {
            // Create default config if file doesn't exist
            let cfg_str = r#"[race]
name = "Tempo Race"
date = "2027-07-25"

[[hours]]
from = "2026-11-16"
hours = 6.0
"#;
            Config::parse(cfg_str).unwrap_or_else(|e| {
                eprintln!("Config parse error: {}", e);
                Config::parse(r#"[race]
name = "Tempo Race"
date = "2027-07-25"
[[hours]]
from = "2026-11-16"
hours = 6.0
"#).unwrap()
            })
        }
    };

    // Fetch dashboard data for context
    let as_of = Local::now().date_naive();
    let oldest = as_of - Duration::days(28);
    
    match (state.client.wellness(oldest, as_of).await, state.client.activities(oldest, as_of).await) {
        (Ok(wellness), Ok(activities)) => {
            let summary = summary::build(as_of, 28, &wellness, &activities);
            let readiness = readiness::assess(
                as_of,
                &wellness,
                summary.fitness.as_ref(),
                &Thresholds::default(),
            );

            // Create chat handler and get response
            let chat_handler = ChatHandler::new(config);
            
            match chat_handler.handle_streaming(
                request.query.clone(),
                Some((summary, readiness)),
            ).await {
                Ok(mut stream) => {
                    // Collect all messages from the receiver using a blocking task
                    let full_response = tokio::task::block_in_place(|| {
                        let response = futures::executor::block_on(async move {
                            let mut full_response = String::new();
                            while let Some(chunk) = stream.recv().await {
                                full_response.push_str(&chunk);
                            }
                            full_response
                        });
                        response
                    });
                    full_response
                }
                Err(e) => format!("Error: {}", e),
            }
        }
        _ => {
            // No API access, use simplified handler
            let chat_handler = ChatHandler::without_api_access();
            
            match chat_handler.handle_streaming(
                request.query.clone(),
                None,
            ).await {
                Ok(mut stream) => {
                    let full_response = tokio::task::block_in_place(|| {
                        let response = futures::executor::block_on(async move {
                            let mut full_response = String::new();
                            while let Some(chunk) = stream.recv().await {
                                full_response.push_str(&chunk);
                            }
                            full_response
                        });
                        response
                    });
                    full_response
                }
                Err(e) => format!("Error: {}", e),
            }
        }
    }
}

pub fn router(client: IntervalsClient) -> Router {
    let state = Arc::new(AppState { client });

    // CORS layer - allow all origins for local development
    use tower_http::cors::{AllowOrigin, CorsLayer};
    
    let cors = CorsLayer::new()
        .allow_origin(AllowOrigin::any())
        .allow_methods([Method::GET, Method::POST, Method::OPTIONS])
        .allow_headers([header::CONTENT_TYPE, header::ACCEPT, header::ORIGIN]);

    Router::new()
        .route("/health", get(health))
        .route("/api/dashboard", get(dashboard))
        .route("/api/chat/stream", post(handle_chat_stream))
        .layer(cors)
        .with_state(state)
}

async fn dashboard(
    State(state): State<Arc<AppState>>,
    Query(params): Query<DashboardQuery>,
) -> Result<Json<DashboardResponse>, (StatusCode, String)> {
    let days = params.days.unwrap_or(28);

    if !(1..=365).contains(&days) {
        return Err((
            StatusCode::BAD_REQUEST,
            "days must be between 1 and 365".into(),
        ));
    }

    let as_of = Local::now().date_naive();

    // Fetch at least 28 days for readiness and recovery baselines.
    let oldest = as_of - Duration::days(days.max(28) - 1);

    let (wellness, activities) = tokio::try_join!(
        state.client.wellness(oldest, as_of),
        state.client.activities(oldest, as_of),
    )
    .map_err(|err| {
        (
            StatusCode::BAD_GATEWAY,
            format!("Failed to fetch Intervals.icu data: {err}"),
        )
    })?;

    let summary = summary::build(as_of, days, &wellness, &activities);

    let readiness = readiness::assess(
        as_of,
        &wellness,
        summary.fitness.as_ref(),
        &Thresholds::default(),
    );

    Ok(Json(DashboardResponse {
        as_of,
        summary,
        readiness,
    }))
}
