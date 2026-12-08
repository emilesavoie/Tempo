use std::path::PathBuf;
use std::sync::Arc;

use axum::{
    extract::{Path, Query, State},
    http::{header, Method, StatusCode},
    routing::{get, post},
    Json, Router,
};
use chrono::{Duration, Local, NaiveDate, Utc};
use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex, RwLock};

use crate::{
    calendar::{self, WorkoutProposal},
    client::IntervalsClient,
    chat::ChatHandler,
    history::{self, Role},
    quota::{QuotaSnapshot, QuotaTracker},
    readiness::{self, Readiness, Thresholds},
    summary::{self, Summary},
    config::Config,
    models::{Activity, Event},
    intensity,
    weekly,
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
    /// Conversations and coach memory, stored beside the config file.
    store: history::Store,
    /// Serialises writing the history file; only one writer at a time.
    history_lock: Mutex<()>,
    /// Gemini usage and the last reported quota reset, shown by the chat.
    quota: Arc<QuotaTracker>,
}

#[derive(Deserialize)]
struct DashboardQuery {
    days: Option<i64>,
}

#[derive(Deserialize)]
struct CalendarQuery {
    /// How many days of completed activities to return, including today.
    days: Option<i64>,
    /// How many days of planned workouts to look ahead.
    ahead: Option<i64>,
}

#[derive(Serialize)]
struct CalendarResponse {
    as_of: NaiveDate,
    activities: Vec<CalendarActivity>,
    planned: Vec<CalendarEvent>,
}

/// A completed session plus the coloured intensity profile the calendar draws.
#[derive(Serialize)]
struct CalendarActivity {
    #[serde(flatten)]
    activity: Activity,
    #[serde(skip_serializing_if = "Option::is_none")]
    profile: Option<intensity::Profile>,
}

/// A planned session plus its profile, read from the structured workout.
#[derive(Serialize)]
struct CalendarEvent {
    #[serde(flatten)]
    event: Event,
    #[serde(skip_serializing_if = "Option::is_none")]
    profile: Option<intensity::Profile>,
}

#[derive(Deserialize)]
struct ChatRequest {
    query: String,
    /// Continue this conversation instead of starting a new one.
    #[serde(default)]
    conversation_id: Option<String>,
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
    /// True when the failure was temporary (Gemini overloaded), so the chat
    /// can offer to ask again instead of ending the conversation there.
    retryable: bool,
    /// A session the coach designed, shown to the athlete as a confirm card.
    /// Nothing is written to the calendar until they accept it.
    #[serde(skip_serializing_if = "Option::is_none")]
    proposal: Option<WorkoutProposal>,
    /// The conversation this exchange was stored in, if it could be saved.
    #[serde(skip_serializing_if = "Option::is_none")]
    conversation_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    title: Option<String>,
}

#[derive(Serialize)]
struct MemoryResponse {
    text: String,
}

#[derive(Deserialize)]
struct MemoryRequest {
    text: String,
}

/// The memory file is for notes, not a transcript; keep it small by hand too.
const MAX_MEMORY_CHARS: usize = 20_000;

/// Bounds on `/api/calendar`, so a bad query cannot ask intervals.icu for years
/// of history.
const MAX_CALENDAR_DAYS: i64 = 90;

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
    Json(
        run_chat(
            &state,
            request.query.trim(),
            request.conversation_id.as_deref(),
            None,
        )
        .await,
    )
}

/// Runs one coach exchange and stores it. Shared by the HTTP route and the
/// scheduled weekly review, so both see the same training context and history.
async fn run_chat(
    state: &Arc<AppState>,
    query: &str,
    conversation_id: Option<&str>,
    title: Option<&str>,
) -> ChatResponse {
    let config = state.config.read().await.clone();
    let query = query.to_string();

    // The earlier messages of this conversation, so the coach can follow it.
    let earlier_messages = conversation_id
        .and_then(|id| state.store.get(id))
        .map(|conversation| conversation.messages)
        .unwrap_or_default();
    // Only the durable notes, never old transcripts, are added to every prompt.
    let memory = state.store.memory_for_prompt();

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

    let chat_handler = ChatHandler::new(config, state.quota.clone());
    let (reply, proposal, retryable) = match chat_handler
        .handle_streaming(
            query.clone(),
            dashboard_data,
            &activities,
            &earlier_messages,
            &memory,
        )
        .await
    {
        Ok((mut stream, retryable)) => {
            let mut full_response = String::new();
            while let Some(chunk) = stream.recv().await {
                full_response.push_str(&chunk);
            }

            // Memory notes are split off first; the workout proposal is always
            // the last block of the reply.
            let (reply, notes) = crate::chat::split_memory(full_response);
            if !notes.is_empty() {
                match state.store.add_memory_notes(&notes) {
                    Ok(added) => eprintln!("coach saved {added} memory note(s)"),
                    Err(err) => eprintln!("could not write the coach memory: {err:#}"),
                }
            }

            // The visible answer is separated from the proposed session. The
            // date is checked here, against the server clock, because the
            // model's idea of "tomorrow" is not trustworthy.
            let (reply, proposal) = crate::chat::split_proposal(reply);
            let proposal = proposal.and_then(|proposal| {
                match proposal.validate(Local::now().date_naive()) {
                    Ok(proposal) => Some(proposal),
                    Err(err) => {
                        eprintln!("dropped a proposed workout: {err}");
                        None
                    }
                }
            });

            (reply, proposal, retryable)
        }
        Err(err) => (format!("Error: {err}"), None, false),
    };

    // The conversation is saved even when the answer is an error message, so
    // the athlete can reopen it and read what happened.
    let saved = save_exchange(
        state,
        conversation_id,
        title,
        &query,
        &reply,
        proposal.clone(),
    )
    .await;

    ChatResponse {
        reply,
        retryable,
        proposal,
        conversation_id: saved.as_ref().map(|(id, _)| id.clone()),
        title: saved.map(|(_, title)| title),
    }
}

/// Appends the exchange to its conversation and returns the id and title.
/// A history failure is logged instead of failing the answer.
async fn save_exchange(
    state: &AppState,
    conversation_id: Option<&str>,
    title: Option<&str>,
    query: &str,
    reply: &str,
    proposal: Option<WorkoutProposal>,
) -> Option<(String, String)> {
    let _guard = state.history_lock.lock().await;

    let user = history::Message {
        role: Role::User,
        content: query.to_string(),
        at: Utc::now(),
        proposal: None,
    };
    let assistant = history::Message {
        role: Role::Assistant,
        content: reply.to_string(),
        at: Utc::now(),
        proposal,
    };

    let saved = match title {
        Some(title) => state
            .store
            .append_exchange_titled(conversation_id, Some(title), query, user, assistant),
        None => state
            .store
            .append_exchange(conversation_id, query, user, assistant),
    };

    match saved {
        Ok(conversation) => Some((conversation.id, conversation.title)),
        Err(err) => {
            eprintln!("could not save the chat history: {err:#}");
            None
        }
    }
}

/// Whether the coach has an API key. Without one, a scheduled review would
/// only store "not configured" once a week.
fn coach_configured() -> bool {
    std::env::var("GEMINI_API_KEY")
        .ok()
        .is_some_and(|key| !key.trim().is_empty())
}

/// True when the reply is a failure message rather than a review worth saving.
fn coach_failed(reply: &str) -> bool {
    reply.starts_with("Error: ") || reply.starts_with("The AI Coach request failed:")
}

/// Writes the Sunday review once the local clock reaches the review window.
/// A failed attempt is not retried until the next restart, so a broken Gemini
/// key cannot hammer the API every minute.
async fn weekly_review_loop(state: Arc<AppState>) {
    let mut ticker = tokio::time::interval(std::time::Duration::from_secs(60));
    let mut attempted: Option<NaiveDate> = None;
    let mut missing_key_notice: Option<NaiveDate> = None;

    loop {
        ticker.tick().await;

        let Some(sunday) = weekly::review_date(Local::now()) else {
            continue;
        };

        let title = weekly::title(sunday);
        if attempted == Some(sunday) || state.store.has_title(&title) {
            continue;
        }

        if !coach_configured() {
            if missing_key_notice != Some(sunday) {
                eprintln!("weekly review for {sunday} skipped: GEMINI_API_KEY is not set");
                missing_key_notice = Some(sunday);
            }
            continue;
        }

        attempted = Some(sunday);
        let response = run_chat(&state, &weekly::prompt(sunday), None, Some(&title)).await;
        if coach_failed(&response.reply) {
            eprintln!("weekly review for {sunday} failed; it will be retried after a restart");
        } else {
            eprintln!("saved the weekly review for {sunday}");
        }
    }
}

/// The conversation list for the chat sidebar, newest first.
async fn list_conversations(
    State(state): State<Arc<AppState>>,
) -> Json<Vec<history::ConversationSummary>> {
    Json(state.store.list())
}

/// One full conversation, including its messages.
async fn get_conversation(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<Json<history::Conversation>, (StatusCode, String)> {
    state
        .store
        .get(&id)
        .map(Json)
        .ok_or_else(|| (StatusCode::NOT_FOUND, "no such conversation".to_string()))
}

async fn delete_conversation(
    State(state): State<Arc<AppState>>,
    Path(id): Path<String>,
) -> Result<StatusCode, (StatusCode, String)> {
    let _guard = state.history_lock.lock().await;
    match state.store.delete(&id) {
        Ok(true) => Ok(StatusCode::NO_CONTENT),
        Ok(false) => Err((StatusCode::NOT_FOUND, "no such conversation".to_string())),
        Err(err) => Err((
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("could not delete the conversation: {err:#}"),
        )),
    }
}

/// Gemini usage measured by Tempo, plus the limit and reset time Google
/// reports when a quota runs out. Polled by the chat header.
async fn ai_quota(State(state): State<Arc<AppState>>) -> Json<QuotaSnapshot> {
    Json(state.quota.snapshot())
}

/// The coach's long-term memory, as shown in the chat sidebar.
async fn get_memory(State(state): State<Arc<AppState>>) -> Json<MemoryResponse> {
    Json(MemoryResponse {
        text: state.store.memory(),
    })
}

/// Replaces the coach's memory, so notes can be corrected or removed.
async fn put_memory(
    State(state): State<Arc<AppState>>,
    Json(request): Json<MemoryRequest>,
) -> Result<Json<MemoryResponse>, (StatusCode, String)> {
    if request.text.chars().count() > MAX_MEMORY_CHARS {
        return Err((
            StatusCode::BAD_REQUEST,
            format!("the coach memory must stay under {MAX_MEMORY_CHARS} characters"),
        ));
    }

    let _guard = state.history_lock.lock().await;
    state.store.write_memory(&request.text).map_err(|err| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            format!("could not write the coach memory: {err:#}"),
        )
    })?;

    Ok(Json(MemoryResponse {
        text: request.text,
    }))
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

/// The calendar tab's data: completed activities for the recent past and the
/// planned workouts coming up. Both come straight from intervals.icu, which is
/// the athlete's single source of truth.
async fn calendar(
    State(state): State<Arc<AppState>>,
    Query(params): Query<CalendarQuery>,
) -> Result<Json<CalendarResponse>, (StatusCode, String)> {
    let days = params.days.unwrap_or(7);
    let ahead = params.ahead.unwrap_or(7);

    if !(1..=MAX_CALENDAR_DAYS).contains(&days) || !(0..=MAX_CALENDAR_DAYS).contains(&ahead) {
        return Err((
            StatusCode::BAD_REQUEST,
            format!(
                "days must be between 1 and {MAX_CALENDAR_DAYS}, ahead between 0 and {MAX_CALENDAR_DAYS}"
            ),
        ));
    }

    let as_of = Local::now().date_naive();
    let oldest = as_of - Duration::days(days - 1);
    let newest = as_of + Duration::days(ahead);

    let (activities, events) = tokio::try_join!(
        state.client.activities(oldest, as_of),
        state.client.events(as_of, newest),
    )
    .map_err(|err| {
        (
            StatusCode::BAD_GATEWAY,
            format!("Failed to fetch the calendar from Intervals.icu: {err}"),
        )
    })?;

    let profiles = intensity::activity_profiles(&state.client, &activities).await;
    let activities = activities
        .into_iter()
        .zip(profiles)
        .map(|(activity, profile)| CalendarActivity { activity, profile })
        .collect();

    let planned = events
        .into_iter()
        .filter(Event::is_workout)
        .map(|event| CalendarEvent {
            profile: event
                .workout_doc
                .as_ref()
                .and_then(intensity::profile_for_planned),
            event,
        })
        .collect();

    Ok(Json(CalendarResponse {
        as_of,
        activities,
        planned,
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
    // History and memory live next to `tricoach.toml`, so the Docker volume
    // that persists the settings persists the conversations too.
    let data_dir = config_path
        .parent()
        .filter(|dir| !dir.as_os_str().is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."));

    let quota = Arc::new(QuotaTracker::new(
        ChatHandler::model_name(),
        ChatHandler::is_configured(),
    ));

    let state = Arc::new(AppState {
        client,
        config: RwLock::new(config),
        config_path,
        store: history::Store::new(data_dir),
        history_lock: Mutex::new(()),
        quota,
    });

    // The weekly review runs on the server's own clock, not on a request.
    tokio::spawn(weekly_review_loop(state.clone()));

    // CORS layer - allow all origins for local development
    use tower_http::cors::{AllowOrigin, CorsLayer};

    let cors = CorsLayer::new()
        .allow_origin(AllowOrigin::any())
        .allow_methods([Method::GET, Method::POST, Method::PUT, Method::OPTIONS])
        .allow_headers([header::CONTENT_TYPE, header::ACCEPT, header::ORIGIN]);

    Router::new()
        .route("/health", get(health))
        .route("/api/dashboard", get(dashboard))
        .route("/api/calendar", get(calendar))
        .route("/api/config", get(get_config).put(put_config))
        .route("/api/chat/stream", post(handle_chat_stream))
        .route("/api/ai/quota", get(ai_quota))
        .route("/api/chat/conversations", get(list_conversations))
        .route(
            "/api/chat/conversations/{id}",
            get(get_conversation).delete(delete_conversation),
        )
        .route("/api/memory", get(get_memory).put(put_memory))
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
