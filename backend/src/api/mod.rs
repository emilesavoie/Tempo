use std::sync::Arc;

use axum::{
    extract::{Query, State},
    http::{header, HeaderValue, Method, StatusCode},
    routing::{get, post},
    Json, Router,
};
use chrono::{Duration, Local, NaiveDate};
use serde::{Deserialize, Serialize};
use tokio::try_join;
use tower_http::cors::{AllowOrigin, CorsLayer};

use crate::{
    client::IntervalsClient,
    chat::ChatHandler,
    readiness::{self, Readiness, Thresholds},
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

async fn health(State(state): State<Arc<AppState>>) -> Json<HealthResponse> {
    Json(HealthResponse { status: "ok".into() })
}

/// Handle streaming chat requests with SSE format
async fn handle_chat_stream(
    State(state): State<Arc<AppState>>,
    Json(request): Json<ChatRequest>,
) -> Result<axum::response::IntoResponse, (StatusCode, String)> {
    // Try to load config for richer responses
    let config = match Config::load("/home/user/Tempo/tricoach.toml") {
        Ok(c) => c,
        Err(_) => Config::parse(&String::new()).unwrap_or_default(),
    };

    let chat_handler = ChatHandler::new(state.client.clone(), config);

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

            let mut stream = chat_handler.handle_streaming(
                request.query.clone(),
                Some((summary, readiness)),
            ).await?;

            // Stream the response using SSE format
            let body = axum::body::streaming(stream);
            
            Ok(axum::response::Response::builder()
                .header("Content-Type", "text/event-stream")
                .header("Cache-Control", "no-cache")
                .header("Connection", "keep-alive")
                .body(body)
            )
        }
        _ => {
            // No API access, use simplified handler
            let chat_handler = ChatHandler::without_api_access();
            
            let mut stream = chat_handler.handle_streaming(
                request.query.clone(),
                None,
            ).await?;

            let body = axum::body::streaming(stream);
            
            Ok(axum::response::Response::builder()
                .header("Content-Type", "text/event-stream")
                .header("Cache-Control", "no-cache")
                .header("Connection", "keep-alive")
                .body(body)
            )
        }
    }
}

pub fn router(client: IntervalsClient) -> Router {
    let state = Arc::new(AppState { client });

    // CORS layer - allow all origins for local development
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

    let (wellness, activities) = try_join!(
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
