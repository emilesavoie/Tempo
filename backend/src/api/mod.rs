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
    calendar::{self, WorkoutProposal},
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

#[derive(Serialize)]
struct ChatResponse {
    reply: String,
    /// A session the coach designed, shown to the athlete as a confirm card.
    /// Nothing is written to the calendar until they accept it.
    #[serde(skip_serializing_if = "Option::is_none")]
    proposal: Option<WorkoutProposal>,
}

/// Body of `POST /api/workouts`: the proposal the athlete confirmed.
#[derive(Deserialize)]
struct CreateWorkoutRequest {
    date: NaiveDate,
    #[serde(rename = "type")]
    kind: String,
    name: String,
    #[serde(default)]
    duration_min: Option<u32>,
    description: String,
}

#[derive(Serialize)]
struct CreateWorkoutResponse {
    ids: Vec<i64>,
    event: calendar::NewEvent,
}

async fn health(State(_state): State<Arc<AppState>>) -> Json<HealthResponse> {
    Json(HealthResponse { status: "ok".into() })
}

/// Handle chat requests through the Gemini-backed coach. The reply is returned
/// in one piece; the route name is kept for compatibility with the frontend.
async fn handle_chat_stream(
    State(state): State<Arc<AppState>>,
    Json(request): Json<ChatRequest>,
) -> Json<ChatResponse> {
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
    let response = match chat_handler
        .handle_streaming(request.query, dashboard_data, &activities)
        .await
    {
        Ok(mut stream) => {
            let mut full_response = String::new();
            while let Some(chunk) = stream.recv().await {
                full_response.push_str(&chunk);
            }

            // The visible answer is separated from the proposed session. The
            // date is checked here, against the server clock, because the
            // model's idea of "tomorrow" is not trustworthy.
            let (reply, proposal) = crate::chat::split_proposal(full_response);
            let proposal = proposal.and_then(|proposal| {
                match proposal.validate(Local::now().date_naive()) {
                    Ok(proposal) => Some(proposal),
                    Err(err) => {
                        eprintln!("dropped a proposed workout: {err}");
                        None
                    }
                }
            });

            ChatResponse { reply, proposal }
        }
        Err(e) => ChatResponse {
            reply: format!("Error: {e}"),
            proposal: None,
        },
    };

    Json(response)
}

/// Writes a confirmed workout to the intervals.icu calendar. Idempotent per
/// date and name, so confirming the same session twice updates one event.
async fn create_workout(
    State(state): State<Arc<AppState>>,
    Json(request): Json<CreateWorkoutRequest>,
) -> Result<Json<CreateWorkoutResponse>, (StatusCode, String)> {
    let proposal = WorkoutProposal {
        date: request.date,
        kind: request.kind,
        name: request.name,
        duration_min: request.duration_min,
        description: request.description,
    }
    .validate(Local::now().date_naive())
    .map_err(|err| (StatusCode::BAD_REQUEST, err))?;

    let event = proposal.to_new_event();
    let reply = state
        .client
        .upsert_events(std::slice::from_ref(&event))
        .await
        .map_err(|err| {
            (
                StatusCode::BAD_GATEWAY,
                format!("intervals.icu did not accept the workout: {err}"),
            )
        })?;

    Ok(Json(CreateWorkoutResponse {
        ids: calendar::event_ids(&reply),
        event,
    }))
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
        .route("/api/workouts", post(create_workout))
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
