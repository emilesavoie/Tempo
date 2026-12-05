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
use tokio::sync::RwLock;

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
    /// Loaded once at startup and updated by `PUT /api/config`.
    config: RwLock<Option<Config>>,
    /// Where `PUT /api/config` writes changes.
    config_path: PathBuf,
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

/// Handle chat requests through the Gemini-backed coach. The reply is returned
/// in one piece; the route name is kept for compatibility with the frontend.
async fn handle_chat_stream(
    State(state): State<Arc<AppState>>,
    Json(request): Json<ChatRequest>,
) -> String {
    let config = state.config.read().await.clone();

    // Fetch dashboard data for context
    let as_of = Local::now().date_naive();
    let oldest = as_of - Duration::days(28);

    let (dashboard_data, activities) = match tokio::try_join!(
        state.client.wellness(oldest, as_of),
        state.client.activities(oldest, as_of),
    ) {
        Ok((wellness, activities)) => {
            let summary = summary::build(as_of, 28, &wellness, &activities);
            let readiness = readiness::assess(
                as_of,
                &wellness,
                summary.fitness.as_ref(),
                &Thresholds::default(),
            );
            (Some((summary, readiness)), activities)
        }
        Err(err) => {
            eprintln!("chat context unavailable: {err}");
            (None, Vec::new())
        }
    };

    let chat_handler = ChatHandler::new(config);
    match chat_handler
        .handle_streaming(request.query, dashboard_data, &activities)
        .await
    {
        Ok(mut stream) => {
            let mut full_response = String::new();
            while let Some(chunk) = stream.recv().await {
                full_response.push_str(&chunk);
            }
            full_response
        }
        Err(e) => format!("Error: {e}"),
    }
}

/// Returns the current training config, or `null` if none has been set up.
async fn get_config(State(state): State<Arc<AppState>>) -> Json<Option<Config>> {
    Json(state.config.read().await.clone())
}

/// Replaces the training config and persists it to the config file.
async fn put_config(
    State(state): State<Arc<AppState>>,
    Json(mut config): Json<Config>,
) -> Result<Json<Config>, (StatusCode, String)> {
    config.hours.sort_by_key(|h| h.from);
    config.rhythm.sort_by_key(|r| r.from);
    config
        .validate()
        .map_err(|err| (StatusCode::BAD_REQUEST, err.to_string()))?;

    let text = config
        .to_toml()
        .map_err(|err| (StatusCode::INTERNAL_SERVER_ERROR, err.to_string()))?;
    tokio::fs::write(&state.config_path, text)
        .await
        .map_err(|err| {
            (
                StatusCode::INTERNAL_SERVER_ERROR,
                format!("failed to write {}: {err}", state.config_path.display()),
            )
        })?;

    *state.config.write().await = Some(config.clone());
    Ok(Json(config))
}

pub fn router(
    client: IntervalsClient,
    config_path: PathBuf,
    config: Option<Config>,
) -> Router {
    let state = Arc::new(AppState {
        client,
        config: RwLock::new(config),
        config_path,
    });

    // CORS layer - allow all origins for local development
    use tower_http::cors::{AllowOrigin, CorsLayer};

    let cors = CorsLayer::new()
        .allow_origin(AllowOrigin::any())
        .allow_methods([Method::GET, Method::POST, Method::PUT, Method::OPTIONS])
        .allow_headers([header::CONTENT_TYPE, header::ACCEPT, header::ORIGIN]);

    Router::new()
        .route("/health", get(health))
        .route("/api/dashboard", get(dashboard))
        .route("/api/config", get(get_config).put(put_config))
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
