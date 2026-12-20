//! Voice Desk (`#/voice`): pure-voice command center decoupled into a fast
//! spoken lobby (STT + Voice Router + Voice Briefing + TTS proxy) and standard
//! background Cybion Threads.
//!
//! Economic invariant: when no browser has `#/voice` open for an account
//! (`!state.voice.has_subscribers(&user.id)`), background Thread completions and
//! Ultimate Machine alerts trigger zero Router/Briefing LLM calls and zero TTS
//! calls.

use std::sync::atomic::{AtomicU64, Ordering};

use axum::{
    extract::Multipart,
    response::sse::{Event, KeepAlive, Sse},
};
use tokio::sync::mpsc;

use super::upstreams::Upstream;
use super::*;

const AUDIO_SPEECH_SUFFIX: &str = "/audio/speech";
const AUDIO_VOICES_SUFFIX: &str = "/audio/voices";
const MAX_VOICE_AUDIO_BYTES: usize = 24 * 1024 * 1024;
const MAX_SPEAK_CHARS: usize = 2000;
const MAX_WAKE_WORDS: usize = 16;
const DEFAULT_WAKE_WORDS: &[&str] = &["Cybion", "赛比翁"];
const DEFAULT_ROUTER_REASONING_EFFORT: &str = "none";

/// Per-user SSE subscriber hub for Voice Desk.
type SubscriberMap = HashMap<String, Vec<(u64, mpsc::Sender<VoiceEvent>)>>;

pub(super) struct DeskHub {
    next_id: AtomicU64,
    subscribers: std::sync::Mutex<SubscriberMap>,
}

impl DeskHub {
    pub(super) fn new() -> Self {
        Self {
            next_id: AtomicU64::new(1),
            subscribers: std::sync::Mutex::new(HashMap::new()),
        }
    }

    pub(super) fn subscribe(
        &self,
        user_id: &str,
    ) -> (mpsc::Receiver<VoiceEvent>, SubscriptionGuard) {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel(64);
        let mut map = self
            .subscribers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        map.entry(user_id.to_owned()).or_default().push((id, tx));
        (
            rx,
            SubscriptionGuard {
                user_id: user_id.to_owned(),
                subscriber_id: id,
            },
        )
    }

    pub(super) fn unsubscribe(&self, user_id: &str, subscriber_id: u64) {
        let mut map = self
            .subscribers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Some(list) = map.get_mut(user_id) {
            list.retain(|(id, _)| *id != subscriber_id);
            if list.is_empty() {
                map.remove(user_id);
            }
        }
    }

    pub(super) fn has_subscribers(&self, user_id: &str) -> bool {
        let mut map = self
            .subscribers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(list) = map.get_mut(user_id) else {
            return false;
        };
        list.retain(|(_, sender)| !sender.is_closed());
        if list.is_empty() {
            map.remove(user_id);
            return false;
        }
        true
    }

    pub(super) fn publish(&self, user_id: &str, event: VoiceEvent) {
        let mut map = self
            .subscribers
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let Some(list) = map.get_mut(user_id) else {
            return;
        };
        list.retain(|(_, sender)| match sender.try_send(event.clone()) {
            Ok(()) => true,
            Err(mpsc::error::TrySendError::Full(_)) => true,
            Err(mpsc::error::TrySendError::Closed(_)) => false,
        });
        if list.is_empty() {
            map.remove(user_id);
        }
    }
}

pub(super) struct SubscriptionGuard {
    user_id: String,
    subscriber_id: u64,
}

#[derive(Clone, Debug, Serialize)]
pub(super) struct VoiceEvent {
    pub(super) id: String,
    pub(super) event_type: String,
    pub(super) priority: String,
    pub(super) thread_id: Option<String>,
    pub(super) thread_title: String,
    pub(super) blocked: bool,
    pub(super) summary: String,
    pub(super) sentences: Vec<String>,
    pub(super) created_at: i64,
}

#[derive(Clone, Debug, Serialize)]
pub(super) struct VoiceSettingsView {
    pub(super) stt_model: String,
    pub(super) effective_stt_model: String,
    pub(super) tts_model: String,
    pub(super) tts_voice: String,
    pub(super) router_model: String,
    pub(super) effective_router_model: String,
    pub(super) router_reasoning_effort: String,
    pub(super) presence_mode: String,
    pub(super) wake_words: Vec<String>,
    pub(super) input_mode: String,
    pub(super) norm_configured: bool,
    pub(super) ready: bool,
    pub(super) updated_at: i64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct UpdateVoiceSettingsInput {
    #[serde(default)]
    pub(super) stt_model: Option<String>,
    #[serde(default)]
    pub(super) tts_model: Option<String>,
    #[serde(default)]
    pub(super) tts_voice: Option<String>,
    #[serde(default)]
    pub(super) router_model: Option<String>,
    #[serde(default)]
    pub(super) router_reasoning_effort: Option<String>,
    #[serde(default)]
    pub(super) presence_mode: Option<String>,
    #[serde(default)]
    pub(super) wake_words: Option<Vec<String>>,
    #[serde(default)]
    pub(super) input_mode: Option<String>,
}

#[derive(Clone, Debug)]
struct StoredVoiceSettings {
    stt_model: String,
    tts_model: String,
    tts_voice: String,
    router_model: String,
    router_reasoning_effort: String,
    presence_mode: String,
    wake_words: Vec<String>,
    input_mode: String,
    updated_at: i64,
}

impl Default for StoredVoiceSettings {
    fn default() -> Self {
        Self {
            stt_model: String::new(),
            tts_model: String::new(),
            tts_voice: String::new(),
            router_model: String::new(),
            router_reasoning_effort: DEFAULT_ROUTER_REASONING_EFFORT.to_owned(),
            presence_mode: "solo".to_owned(),
            wake_words: DEFAULT_WAKE_WORDS.iter().map(|s| (*s).to_owned()).collect(),
            input_mode: "vad".to_owned(),
            updated_at: 0,
        }
    }
}

fn load_stored_settings(connection: &Connection) -> Result<StoredVoiceSettings, ApiError> {
    let row = connection
        .query_row(
            "SELECT stt_model,tts_model,tts_voice,router_model,router_reasoning_effort,presence_mode,wake_words,input_mode,updated_at
             FROM voice_settings WHERE id=1",
            [],
            |row| {
                let wake_json: String = row.get(6)?;
                let wake_words = serde_json::from_str::<Vec<String>>(&wake_json)
                    .unwrap_or_else(|_| DEFAULT_WAKE_WORDS.iter().map(|s| (*s).to_owned()).collect());
                let raw_effort: String = row.get(4)?;
                let router_reasoning_effort = if raw_effort.trim().is_empty() {
                    DEFAULT_ROUTER_REASONING_EFFORT.to_owned()
                } else {
                    raw_effort
                };
                Ok(StoredVoiceSettings {
                    stt_model: row.get(0)?,
                    tts_model: row.get(1)?,
                    tts_voice: row.get(2)?,
                    router_model: row.get(3)?,
                    router_reasoning_effort,
                    presence_mode: row.get(5)?,
                    wake_words,
                    input_mode: row.get(7)?,
                    updated_at: row.get(8)?,
                })
            },
        )
        .optional()?;
    Ok(row.unwrap_or_default())
}

fn build_settings_view(connection: &Connection) -> Result<VoiceSettingsView, ApiError> {
    let stored = load_stored_settings(connection)?;
    let defaults = load_default_preset(connection)?;
    let norm_configured = upstreams::has_account(connection)?;
    let effective_stt_model = if !stored.stt_model.trim().is_empty() {
        stored.stt_model.trim().to_owned()
    } else {
        defaults.audio_transcription_model.unwrap_or_default()
    };
    let effective_router_model = if !stored.router_model.trim().is_empty() {
        stored.router_model.trim().to_owned()
    } else {
        defaults.model
    };
    let ready = norm_configured
        && !effective_stt_model.is_empty()
        && !stored.tts_model.trim().is_empty()
        && !stored.tts_voice.trim().is_empty();
    Ok(VoiceSettingsView {
        stt_model: stored.stt_model,
        effective_stt_model,
        tts_model: stored.tts_model,
        tts_voice: stored.tts_voice,
        router_model: stored.router_model,
        effective_router_model,
        router_reasoning_effort: stored.router_reasoning_effort,
        presence_mode: stored.presence_mode,
        wake_words: stored.wake_words,
        input_mode: stored.input_mode,
        norm_configured,
        ready,
        updated_at: stored.updated_at,
    })
}

fn clean_optional_field(value: String, field: &str, max_len: usize) -> Result<String, ApiError> {
    let trimmed = value.trim().to_owned();
    if trimmed.chars().count() > max_len || trimmed.chars().any(char::is_control) {
        return Err(ApiError::bad_request(format!(
            "{field} must contain at most {max_len} visible characters"
        )));
    }
    Ok(trimmed)
}

fn clean_wake_words(words: Vec<String>) -> Result<Vec<String>, ApiError> {
    if words.len() > MAX_WAKE_WORDS {
        return Err(ApiError::bad_request(format!(
            "at most {MAX_WAKE_WORDS} wake words are allowed"
        )));
    }
    let mut cleaned = Vec::with_capacity(words.len());
    for word in words {
        let trimmed = word.trim();
        if trimmed.is_empty() {
            continue;
        }
        if trimmed.chars().count() > 40 || trimmed.chars().any(char::is_control) {
            return Err(ApiError::bad_request(
                "each wake word must contain 1-40 visible characters",
            ));
        }
        if !cleaned
            .iter()
            .any(|existing: &String| existing.eq_ignore_ascii_case(trimmed))
        {
            cleaned.push(trimmed.to_owned());
        }
    }
    Ok(cleaned)
}

pub(super) async fn read_settings(
    State(state): State<AppState>,
    axum::Extension(identity): axum::Extension<Caller>,
) -> Result<Json<VoiceSettingsView>, ApiError> {
    let view = user_db(&state, &identity.user, true, |connection| {
        build_settings_view(connection)
    })
    .await?;
    Ok(Json(view))
}

pub(super) async fn update_settings(
    State(state): State<AppState>,
    axum::Extension(identity): axum::Extension<Caller>,
    Json(input): Json<UpdateVoiceSettingsInput>,
) -> Result<Json<VoiceSettingsView>, ApiError> {
    let view = user_db(&state, &identity.user, true, move |connection| {
        let mut current = load_stored_settings(connection)?;
        if let Some(value) = input.stt_model {
            current.stt_model = clean_optional_field(value, "stt_model", 160)?;
        }
        if let Some(value) = input.tts_model {
            current.tts_model = clean_optional_field(value, "tts_model", 160)?;
        }
        if let Some(value) = input.tts_voice {
            current.tts_voice = clean_optional_field(value, "tts_voice", 160)?;
        }
        if let Some(value) = input.router_model {
            current.router_model = clean_optional_field(value, "router_model", 160)?;
        }
        if let Some(value) = input.router_reasoning_effort {
            current.router_reasoning_effort = reasoning_effort(value.trim().to_owned())?;
        }
        if let Some(value) = input.presence_mode {
            match value.trim() {
                "solo" => current.presence_mode = "solo".to_owned(),
                "shared" => current.presence_mode = "shared".to_owned(),
                _ => {
                    return Err(ApiError::bad_request(
                        "presence_mode must be solo or shared",
                    ))
                }
            }
        }
        if let Some(words) = input.wake_words {
            current.wake_words = clean_wake_words(words)?;
        }
        if let Some(value) = input.input_mode {
            match value.trim() {
                "vad" => current.input_mode = "vad".to_owned(),
                "ptt" => current.input_mode = "ptt".to_owned(),
                _ => return Err(ApiError::bad_request("input_mode must be vad or ptt")),
            }
        }
        current.updated_at = now();
        let wake_json =
            serde_json::to_string(&current.wake_words).map_err(ApiError::internal)?;
        connection.execute(
            "INSERT INTO voice_settings(id,stt_model,tts_model,tts_voice,router_model,router_reasoning_effort,presence_mode,wake_words,input_mode,updated_at)
             VALUES(1,?,?,?,?,?,?,?,?,?)
             ON CONFLICT(id) DO UPDATE SET
               stt_model=excluded.stt_model,
               tts_model=excluded.tts_model,
               tts_voice=excluded.tts_voice,
               router_model=excluded.router_model,
               router_reasoning_effort=excluded.router_reasoning_effort,
               presence_mode=excluded.presence_mode,
               wake_words=excluded.wake_words,
               input_mode=excluded.input_mode,
               updated_at=excluded.updated_at",
            params![
                current.stt_model,
                current.tts_model,
                current.tts_voice,
                current.router_model,
                current.router_reasoning_effort,
                current.presence_mode,
                wake_json,
                current.input_mode,
                current.updated_at
            ],
        )?;
        build_settings_view(connection)
    })
    .await?;
    Ok(Json(view))
}

#[derive(Debug, Deserialize)]
pub(super) struct VoicesQuery {
    pub(super) model: String,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(super) struct VoiceOption {
    pub(super) id: String,
    pub(super) name: String,
    #[serde(default)]
    pub(super) note: Option<String>,
}

#[derive(Debug, Serialize)]
pub(super) struct VoiceCatalogView {
    pub(super) model: String,
    pub(super) voices: Vec<VoiceOption>,
}

#[derive(Deserialize)]
struct UpstreamVoicesResponse {
    #[serde(default)]
    data: Vec<VoiceOption>,
}

pub(super) async fn list_voices(
    State(state): State<AppState>,
    axum::Extension(identity): axum::Extension<Caller>,
    Query(query): Query<VoicesQuery>,
) -> Result<Json<VoiceCatalogView>, ApiError> {
    let model = clean_optional_field(query.model, "model", 160)?;
    if model.is_empty() {
        return Err(ApiError::bad_request("model query parameter is required"));
    }
    let upstream = user_db(&state, &identity.user, true, |connection| upstreams::account(connection))
        .await?
        .ok_or_else(|| {
            ApiError::conflict("no inference endpoint configured: paste a Norm consumer key in Personal settings first")
        })?;
    let response = state
        .client
        .get(format!(
            "{}{}",
            upstream.base_url.trim_end_matches('/'),
            AUDIO_VOICES_SUFFIX
        ))
        .bearer_auth(upstream.api_key.as_str())
        .query(&[("model", model.as_str())])
        .timeout(Duration::from_secs(15))
        .send()
        .await
        .map_err(|_| ApiError::unavailable("voice catalog is temporarily unavailable"))?;
    let status = response.status();
    if !status.is_success() {
        let body = response.text().await.unwrap_or_default();
        let detail = upstream_error_detail(&body);
        return Err(ApiError::unavailable(format!(
            "upstream voice catalog returned HTTP {}: {}",
            status.as_u16(),
            truncate_chars(&detail, 240)
        )));
    }
    let parsed: UpstreamVoicesResponse = response
        .json()
        .await
        .map_err(|_| ApiError::unavailable("voice catalog returned an invalid response"))?;
    Ok(Json(VoiceCatalogView {
        model,
        voices: parsed.data,
    }))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SpeakInput {
    pub(super) text: String,
    #[serde(default)]
    pub(super) model: Option<String>,
    #[serde(default)]
    pub(super) voice: Option<String>,
}

pub(super) async fn speak(
    State(state): State<AppState>,
    axum::Extension(identity): axum::Extension<Caller>,
    Json(input): Json<SpeakInput>,
) -> Result<Response, ApiError> {
    let text = input.text.trim().to_owned();
    if text.is_empty() || text.chars().count() > MAX_SPEAK_CHARS {
        return Err(ApiError::bad_request(format!(
            "text must contain 1-{MAX_SPEAK_CHARS} characters"
        )));
    }
    let (settings, upstream) = user_db(&state, &identity.user, true, |connection| {
        Ok((
            build_settings_view(connection)?,
            upstreams::account(connection)?,
        ))
    })
    .await?;
    let upstream = upstream.ok_or_else(|| {
        ApiError::conflict("no inference endpoint configured: paste a Norm consumer key in Personal settings first")
    })?;
    let model = input
        .model
        .map(|value| clean_optional_field(value, "model", 160))
        .transpose()?
        .filter(|value| !value.is_empty())
        .unwrap_or(settings.tts_model);
    let voice = input
        .voice
        .map(|value| clean_optional_field(value, "voice", 160))
        .transpose()?
        .filter(|value| !value.is_empty())
        .unwrap_or(settings.tts_voice);
    if model.is_empty() || voice.is_empty() {
        return Err(ApiError::conflict(
            "text-to-speech model and voice must be configured in Voice Desk settings first",
        ));
    }

    let response = state
        .client
        .post(format!(
            "{}{}",
            upstream.base_url.trim_end_matches('/'),
            AUDIO_SPEECH_SUFFIX
        ))
        .bearer_auth(upstream.api_key.as_str())
        .header("originator", CYBION_ORIGINATOR)
        .json(&json!({
            "model": model,
            "input": text,
            "voice": voice,
        }))
        .timeout(Duration::from_secs(45))
        .send()
        .await
        .map_err(|_| ApiError::unavailable("text-to-speech is temporarily unavailable"))?;
    let status = response.status();
    if !status.is_success() {
        let body = response.text().await.unwrap_or_default();
        let detail = upstream_error_detail(&body);
        return Err(ApiError::unavailable(format!(
            "text-to-speech was rejected (HTTP {}): {}",
            status.as_u16(),
            truncate_chars(&detail, 240)
        )));
    }
    let content_type = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("audio/wav")
        .to_owned();
    let bytes = response
        .bytes()
        .await
        .map_err(|_| ApiError::unavailable("failed to read synthesized speech bytes"))?;
    Response::builder()
        .status(StatusCode::OK)
        .header(header::CONTENT_TYPE, content_type)
        .header(header::CACHE_CONTROL, "no-store")
        .body(Body::from(bytes))
        .map_err(ApiError::internal)
}

#[derive(Clone, Debug, Serialize)]
pub(super) struct VoiceThreadSummary {
    pub(super) id: String,
    pub(super) title: String,
    pub(super) status: String,
    pub(super) display_status: String,
    pub(super) blocked: bool,
    pub(super) running_summary: Option<String>,
    pub(super) latest_preview: String,
    pub(super) updated_at: i64,
}

#[derive(Debug, Serialize)]
pub(super) struct VoiceDeskStateView {
    pub(super) settings: VoiceSettingsView,
    pub(super) threads: Vec<VoiceThreadSummary>,
}

fn load_voice_threads(
    connection: &Connection,
    limit: usize,
) -> Result<Vec<VoiceThreadSummary>, ApiError> {
    let mut statement = connection.prepare(
        "SELECT id, title, status, blocked, updated_at
         FROM threads
         WHERE archived_at IS NULL
         ORDER BY updated_at DESC
         LIMIT ?",
    )?;
    let rows = statement
        .query_map([limit as i64], |row| {
            let id: String = row.get(0)?;
            let title: String = row.get(1)?;
            let status: String = row.get(2)?;
            let blocked: bool = row.get::<_, i64>(3)? != 0;
            let updated_at: i64 = row.get(4)?;
            Ok((id, title, status, blocked, updated_at))
        })?
        .collect::<std::result::Result<Vec<_>, _>>()?;

    let mut out = Vec::with_capacity(rows.len());
    for (id, title, status, blocked, updated_at) in rows {
        let display_status = if status == "running" {
            "running".to_owned()
        } else if blocked {
            "blocked".to_owned()
        } else {
            status.clone()
        };
        let latest_preview = latest_thread_preview(connection, &id)?;
        out.push(VoiceThreadSummary {
            id,
            title,
            status,
            display_status,
            blocked,
            running_summary: None,
            latest_preview,
            updated_at,
        });
    }
    Ok(out)
}

fn latest_thread_preview(connection: &Connection, thread_id: &str) -> Result<String, ApiError> {
    let payload: Option<String> = connection
        .query_row(
            "SELECT payload FROM history_records
             WHERE thread_id=? AND kind IN ('response_output','input')
             ORDER BY id DESC LIMIT 1",
            [thread_id],
            |row| row.get(0),
        )
        .optional()?;
    let Some(payload) = payload else {
        return Ok(String::new());
    };
    let Ok(value) = serde_json::from_str::<Value>(&payload) else {
        return Ok(String::new());
    };
    let text = extract_text_from_record(&value);
    Ok(truncate_chars(&strip_markdown_for_speech(&text), 160))
}

fn extract_text_from_record(value: &Value) -> String {
    if let Some(content) = value.get("content").and_then(Value::as_str) {
        return content.to_owned();
    }
    if let Some(parts) = value.get("content").and_then(Value::as_array) {
        let mut fragments = Vec::new();
        for part in parts {
            if let Some(text) = part.get("text").and_then(Value::as_str) {
                fragments.push(text);
            }
        }
        if !fragments.is_empty() {
            return fragments.join(" ");
        }
    }
    if let Some(text) = value.get("text").and_then(Value::as_str) {
        return text.to_owned();
    }
    String::new()
}

pub(super) async fn desk_state(
    State(state): State<AppState>,
    axum::Extension(identity): axum::Extension<Caller>,
) -> Result<Json<VoiceDeskStateView>, ApiError> {
    let (settings, mut threads) = user_db(&state, &identity.user, true, |connection| {
        Ok((
            build_settings_view(connection)?,
            load_voice_threads(connection, 20)?,
        ))
    })
    .await?;
    let phases = state.live_phases().await;
    for thread in &mut threads {
        if let Some((phase, _since)) = phases.get(&(identity.user.id.clone(), thread.id.clone())) {
            let label = match phase {
                run_phase::Phase::Kernel => "kernel",
                run_phase::Phase::Inference => "inference",
                run_phase::Phase::Device => "device",
            };
            thread.running_summary = Some(label.to_owned());
        }
    }
    Ok(Json(VoiceDeskStateView { settings, threads }))
}

pub(super) async fn events(
    State(state): State<AppState>,
    axum::Extension(identity): axum::Extension<Caller>,
) -> Sse<impl futures_util::Stream<Item = Result<Event, Infallible>>> {
    let (mut rx, guard) = state.voice.subscribe(&identity.user.id);
    let hub = state.voice.clone();
    let stream = async_stream::stream! {
        struct LiveGuard {
            hub: Arc<DeskHub>,
            guard: SubscriptionGuard,
        }
        impl Drop for LiveGuard {
            fn drop(&mut self) {
                self.hub.unsubscribe(&self.guard.user_id, self.guard.subscriber_id);
            }
        }
        let _live = LiveGuard { hub, guard };

        let ready_payload = json!({ "connected": true, "ts": now() }).to_string();
        yield Ok(Event::default().event("ready").data(ready_payload));

        while let Some(event) = rx.recv().await {
            if let Ok(data) = serde_json::to_string(&event) {
                yield Ok(Event::default().event(event.event_type.clone()).data(data));
            }
        }
    };
    Sse::new(stream).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(15))
            .text("keepalive"),
    )
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub(super) struct RouterDecision {
    pub(super) action: String,
    #[serde(default)]
    pub(super) thread_id: Option<String>,
    #[serde(default)]
    pub(super) control_op: Option<String>,
    #[serde(default)]
    pub(super) title: Option<String>,
    #[serde(default)]
    pub(super) prompt: Option<String>,
    #[serde(default)]
    pub(super) reply: String,
    #[serde(default)]
    pub(super) confirm_required: bool,
    #[serde(default)]
    pub(super) ambient_reason: Option<String>,
}

#[derive(Debug, Serialize)]
pub(super) struct UtteranceView {
    pub(super) transcript: String,
    pub(super) audio_ref: Option<String>,
    pub(super) media_type: Option<String>,
    pub(super) decision: RouterDecision,
    pub(super) sentences: Vec<String>,
    pub(super) dispatched: bool,
    pub(super) dispatched_thread_id: Option<String>,
    pub(super) target_thread_title: Option<String>,
}

pub(super) async fn utterance(
    State(state): State<AppState>,
    axum::Extension(identity): axum::Extension<Caller>,
    mut multipart: Multipart,
) -> Result<Json<UtteranceView>, ApiError> {
    let mut audio_bytes: Option<Vec<u8>> = None;
    let mut audio_media_type = "audio/webm".to_owned();
    let mut text_input: Option<String> = None;
    let mut focus_thread_id: Option<String> = None;
    let mut presence_override: Option<String> = None;
    let mut hot_window_active = false;
    let mut language: Option<String> = None;
    let mut auto_dispatch = false;

    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|error| ApiError::bad_request(format!("invalid multipart payload: {error}")))?
    {
        let name = field.name().unwrap_or_default().to_owned();
        match name.as_str() {
            "audio" | "file" => {
                if let Some(content_type) = field.content_type() {
                    let base = content_type
                        .split(';')
                        .next()
                        .unwrap_or("audio/webm")
                        .trim();
                    if !base.is_empty() {
                        audio_media_type = base.to_owned();
                    }
                }
                let bytes = field
                    .bytes()
                    .await
                    .map_err(|_| ApiError::bad_request("failed to read audio upload"))?;
                if bytes.len() > MAX_VOICE_AUDIO_BYTES {
                    return Err(ApiError::bad_request("audio clip exceeds 24 MiB limit"));
                }
                if !bytes.is_empty() {
                    audio_bytes = Some(bytes.to_vec());
                }
            }
            "text" => {
                let value = field
                    .text()
                    .await
                    .map_err(|_| ApiError::bad_request("invalid text field"))?;
                let trimmed = value.trim();
                if !trimmed.is_empty() {
                    text_input = Some(trimmed.to_owned());
                }
            }
            "focus_thread_id" => {
                let value = field.text().await.unwrap_or_default();
                let trimmed = value.trim();
                if !trimmed.is_empty() {
                    focus_thread_id = Some(trimmed.to_owned());
                }
            }
            "presence_mode" => {
                let value = field.text().await.unwrap_or_default();
                let trimmed = value.trim();
                if trimmed == "solo" || trimmed == "shared" {
                    presence_override = Some(trimmed.to_owned());
                }
            }
            "hot_window_active" => {
                let value = field.text().await.unwrap_or_default();
                hot_window_active = matches!(value.trim(), "1" | "true" | "yes");
            }
            "language" => {
                let value = field.text().await.unwrap_or_default();
                let trimmed = value.trim();
                if !trimmed.is_empty() {
                    language = Some(trimmed.to_owned());
                }
            }
            "auto_dispatch" => {
                let value = field.text().await.unwrap_or_default();
                auto_dispatch = matches!(value.trim(), "1" | "true" | "yes");
            }
            _ => {}
        }
    }

    let (settings, upstream, threads) = user_db(&state, &identity.user, true, |connection| {
        Ok((
            build_settings_view(connection)?,
            upstreams::account(connection)?,
            load_voice_threads(connection, 15)?,
        ))
    })
    .await?;
    let upstream = upstream.ok_or_else(|| {
        ApiError::conflict("no inference endpoint configured: paste a Norm consumer key in Personal settings first")
    })?;

    let (transcript, audio_ref, media_type) = if let Some(bytes) = audio_bytes {
        if settings.effective_stt_model.is_empty() {
            return Err(ApiError::conflict(
                "speech-to-text model must be configured in Voice Desk settings first",
            ));
        }
        let reference = objects::put(&state.data_dir, &bytes)?;
        let (text, _req_id) = transcribe_audio(
            &state,
            &upstream,
            bytes,
            &audio_media_type,
            &settings.effective_stt_model,
            language.as_deref(),
            None,
        )
        .await?;
        let stt_model = settings.effective_stt_model.clone();
        let ref_for_db = reference.clone();
        let text_for_db = text.clone();
        user_db(&state, &identity.user, true, move |connection| {
            save_audio_transcript(connection, &ref_for_db, &text_for_db, &stt_model, now())
        })
        .await?;
        (text, Some(reference), Some(audio_media_type))
    } else if let Some(text) = text_input {
        (text, None, None)
    } else {
        return Err(ApiError::bad_request(
            "either an audio clip or text input is required",
        ));
    };

    let presence_mode = presence_override.unwrap_or_else(|| settings.presence_mode.clone());
    if presence_mode == "shared"
        && !hot_window_active
        && !matches_wake_word(&transcript, &settings.wake_words)
    {
        return Ok(Json(UtteranceView {
            transcript,
            audio_ref,
            media_type,
            decision: RouterDecision {
                action: "ignore_ambient".to_owned(),
                thread_id: None,
                control_op: None,
                title: None,
                prompt: None,
                reply: String::new(),
                confirm_required: false,
                ambient_reason: Some("wake_word_missing".to_owned()),
            },
            sentences: Vec::new(),
            dispatched: false,
            dispatched_thread_id: None,
            target_thread_title: None,
        }));
    }

    let decision = call_voice_router(
        &state,
        &upstream,
        &settings.effective_router_model,
        &settings.router_reasoning_effort,
        &transcript,
        focus_thread_id.as_deref(),
        &presence_mode,
        &threads,
        language.as_deref(),
    )
    .await?;

    let target_thread_title = decision
        .thread_id
        .as_deref()
        .and_then(|id| threads.iter().find(|t| t.id == id))
        .map(|t| t.title.clone())
        .or_else(|| decision.title.clone());
    let sentences = split_sentences(&decision.reply);

    let mut dispatched = false;
    let mut dispatched_thread_id = None;
    if auto_dispatch
        && !decision.confirm_required
        && matches!(
            decision.action.as_str(),
            "start_thread" | "append_input" | "control"
        )
        && (decision.action != "control" || decision.control_op.as_deref() == Some("cancel"))
    {
        let result = execute_dispatch(
            &state,
            &identity.user,
            DispatchInput {
                action: if decision.action == "control" {
                    "cancel".to_owned()
                } else {
                    decision.action.clone()
                },
                thread_id: decision.thread_id.clone(),
                title: decision.title.clone(),
                prompt: decision.prompt.clone().or_else(|| Some(transcript.clone())),
                audio_ref: audio_ref.clone(),
                media_type: media_type.clone(),
            },
        )
        .await?;
        dispatched = true;
        dispatched_thread_id = Some(result.thread_id);
    }

    Ok(Json(UtteranceView {
        transcript,
        audio_ref,
        media_type,
        decision,
        sentences,
        dispatched,
        dispatched_thread_id,
        target_thread_title,
    }))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct DispatchInput {
    pub(super) action: String,
    #[serde(default)]
    pub(super) thread_id: Option<String>,
    #[serde(default)]
    pub(super) title: Option<String>,
    #[serde(default)]
    pub(super) prompt: Option<String>,
    #[serde(default)]
    pub(super) audio_ref: Option<String>,
    #[serde(default)]
    pub(super) media_type: Option<String>,
}

#[derive(Debug, Serialize)]
pub(super) struct DispatchView {
    pub(super) ok: bool,
    pub(super) action: String,
    pub(super) thread_id: String,
    pub(super) title: String,
}

pub(super) async fn dispatch(
    State(state): State<AppState>,
    axum::Extension(identity): axum::Extension<Caller>,
    Json(input): Json<DispatchInput>,
) -> Result<Json<DispatchView>, ApiError> {
    Ok(Json(execute_dispatch(&state, &identity.user, input).await?))
}

fn build_voice_input_payload(
    prompt: &str,
    audio_ref: Option<&str>,
    media_type: Option<&str>,
) -> Result<Value, ApiError> {
    let text = prompt.trim();
    if text.is_empty() || text.chars().count() > 100_000 {
        return Err(ApiError::bad_request(
            "prompt must contain 1-100000 characters",
        ));
    }
    let valid_ref = audio_ref.filter(|reference| {
        reference.len() == 64 && reference.bytes().all(|byte| byte.is_ascii_hexdigit())
    });
    if let Some(reference) = valid_ref {
        Ok(json!({
            "role": "user",
            "content": [
                { "type": "input_text", "text": text },
                {
                    "type": "input_audio",
                    "audio_ref": reference,
                    "media_type": media_type.unwrap_or("audio/webm"),
                }
            ]
        }))
    } else {
        Ok(json!({ "role": "user", "content": text }))
    }
}

async fn execute_dispatch(
    state: &AppState,
    user: &User,
    input: DispatchInput,
) -> Result<DispatchView, ApiError> {
    match input.action.as_str() {
        "start_thread" => {
            let prompt = input
                .prompt
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| ApiError::bad_request("prompt is required for start_thread"))?
                .to_owned();
            let create_input: CreateThreadInput = serde_json::from_value(json!({
                "title": input.title.filter(|value| !value.trim().is_empty())
            }))
            .map_err(ApiError::internal)?;
            let thread = create_thread_for(state, user, create_input, ThreadOrigin::Web).await?;
            let payload = build_voice_input_payload(
                &prompt,
                input.audio_ref.as_deref(),
                input.media_type.as_deref(),
            )?;
            enqueue_request(state.clone(), user.clone(), thread.id.clone(), payload).await?;
            Ok(DispatchView {
                ok: true,
                action: "start_thread".to_owned(),
                thread_id: thread.id,
                title: thread.title,
            })
        }
        "append_input" => {
            let id = input
                .thread_id
                .as_deref()
                .ok_or_else(|| ApiError::bad_request("thread_id is required for append_input"))?;
            let id = thread_id(id)?;
            let prompt = input
                .prompt
                .as_deref()
                .map(str::trim)
                .filter(|value| !value.is_empty())
                .ok_or_else(|| ApiError::bad_request("prompt is required for append_input"))?
                .to_owned();
            let thread = read_thread_for(state, user, id.clone()).await?;
            ensure_thread_upstream(state, user, &id).await?;
            let payload = build_voice_input_payload(
                &prompt,
                input.audio_ref.as_deref(),
                input.media_type.as_deref(),
            )?;
            enqueue_request(state.clone(), user.clone(), id.clone(), payload).await?;
            Ok(DispatchView {
                ok: true,
                action: "append_input".to_owned(),
                thread_id: id,
                title: thread.title,
            })
        }
        "cancel" => {
            let id = input
                .thread_id
                .as_deref()
                .ok_or_else(|| ApiError::bad_request("thread_id is required for cancel"))?;
            let id = thread_id(id)?;
            let thread = thread_controls::cancel_for(state, user, id.clone()).await?;
            Ok(DispatchView {
                ok: true,
                action: "cancel".to_owned(),
                thread_id: id,
                title: thread.title,
            })
        }
        other => Err(ApiError::bad_request(format!(
            "unsupported voice dispatch action: {other}"
        ))),
    }
}

async fn lightweight_responses_text(
    state: &AppState,
    upstream: &Upstream,
    model: &str,
    reasoning_effort: &str,
    system_prompt: &str,
    user_prompt: &str,
) -> Result<String, ApiError> {
    let payload = json!({
        "model": model,
        "stream": false,
        "reasoning": { "effort": reasoning_effort },
        "input": [
            { "role": "developer", "content": system_prompt },
            { "role": "user", "content": user_prompt },
        ]
    });
    let response = state
        .client
        .post(format!(
            "{}/responses",
            upstream.base_url.trim_end_matches('/')
        ))
        .bearer_auth(upstream.api_key.as_str())
        .header("originator", CYBION_ORIGINATOR)
        .header(SESSION_ID_HEADER, Uuid::new_v4().to_string())
        .json(&payload)
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .map_err(|_| ApiError::unavailable("voice router upstream is temporarily unavailable"))?;
    let status = response.status();
    if !status.is_success() {
        let body = response.text().await.unwrap_or_default();
        let detail = upstream_error_detail(&body);
        return Err(ApiError::unavailable(format!(
            "voice router upstream returned HTTP {}: {}",
            status.as_u16(),
            truncate_chars(&detail, 240)
        )));
    }
    let body: Value = response
        .json()
        .await
        .map_err(|_| ApiError::unavailable("voice router upstream returned invalid JSON"))?;
    response_text(&body)
        .filter(|text| !text.trim().is_empty())
        .ok_or_else(|| ApiError::unavailable("voice router upstream returned empty text"))
}

#[allow(clippy::too_many_arguments)]
async fn call_voice_router(
    state: &AppState,
    upstream: &Upstream,
    model: &str,
    reasoning_effort: &str,
    transcript: &str,
    focus_thread_id: Option<&str>,
    presence_mode: &str,
    threads: &[VoiceThreadSummary],
    language: Option<&str>,
) -> Result<RouterDecision, ApiError> {
    let lang_hint = match language {
        Some(l) if l.starts_with("en") => "English",
        Some(l) if l.starts_with("zh") => "Chinese",
        _ => "match the user's spoken language",
    };
    let board: Vec<Value> = threads
        .iter()
        .map(|thread| {
            json!({
                "id": thread.id,
                "title": thread.title,
                "status": thread.display_status,
                "blocked": thread.blocked,
                "preview": thread.latest_preview,
            })
        })
        .collect();
    let system_prompt = format!(
        "You are Cybion Voice Router, the low-latency spoken front-desk for an AI agent workbench.\n\
         Decide how to route one spoken user utterance and reply in 1 crisp spoken sentence ({lang_hint}, no Markdown, no bullet points).\n\
         Return STRICT JSON ONLY with these fields:\n\
         {{\"action\":\"append_input|start_thread|answer_directly|control|clarify|ignore_ambient\",\
         \"thread_id\":string|null,\"control_op\":\"cancel|focus|brief_status\"|null,\
         \"title\":string|null,\"prompt\":string|null,\"reply\":string,\
         \"confirm_required\":boolean,\"ambient_reason\":string|null}}\n\
         Rules:\n\
         1. If the utterance is clearly third-party bystander chatter, TV/media playback, or side conversation not addressed to Cybion, return action=\"ignore_ambient\" with empty reply and short ambient_reason.\n\
         2. If the user asks about current threads/status (e.g. 'what is running', 'status'), answer directly from the thread board with action=\"answer_directly\".\n\
         3. If the user refers to an existing thread (or continues the focus_thread_id), return action=\"append_input\" with that thread_id and cleaned prompt.\n\
         4. If the user gives a new task unrelated to existing threads, return action=\"start_thread\" with a concise title (<=20 chars) and cleaned prompt.\n\
         5. If the user asks to stop/cancel a running thread, return action=\"control\" with control_op=\"cancel\" and thread_id.\n\
         6. If ambiguous between two threads, return action=\"clarify\" and ask one brief spoken question.\n\
         7. Set confirm_required=true ONLY for destructive/irreversible actions (delete, deploy production, send money, cancel critical task).\n\
         8. Keep reply under 45 Chinese characters or 25 English words so TTS speaks immediately."
    );
    let user_prompt = serde_json::to_string(&json!({
        "presence_mode": presence_mode,
        "focus_thread_id": focus_thread_id,
        "threads": board,
        "transcript": transcript,
    }))
    .map_err(ApiError::internal)?;

    match lightweight_responses_text(
        state,
        upstream,
        model,
        reasoning_effort,
        &system_prompt,
        &user_prompt,
    )
    .await
    {
        Ok(raw) => Ok(parse_router_decision(&raw, transcript, focus_thread_id)),
        Err(error) => {
            tracing::warn!(error = %error.message, "voice router call failed; falling back to focus/new thread");
            if let Some(focus) = focus_thread_id.filter(|id| threads.iter().any(|t| t.id == *id)) {
                Ok(RouterDecision {
                    action: "append_input".to_owned(),
                    thread_id: Some(focus.to_owned()),
                    control_op: None,
                    title: None,
                    prompt: Some(transcript.to_owned()),
                    reply: "收到，正在发给当前焦点线程。".to_owned(),
                    confirm_required: false,
                    ambient_reason: None,
                })
            } else {
                Ok(RouterDecision {
                    action: "start_thread".to_owned(),
                    thread_id: None,
                    control_op: None,
                    title: Some(truncate_chars(transcript, 24)),
                    prompt: Some(transcript.to_owned()),
                    reply: "收到，正在为你新建线程处理。".to_owned(),
                    confirm_required: false,
                    ambient_reason: None,
                })
            }
        }
    }
}

pub(super) fn parse_router_decision(
    raw: &str,
    transcript: &str,
    focus_thread_id: Option<&str>,
) -> RouterDecision {
    let trimmed = raw.trim();
    let candidate = extract_json_object(trimmed).unwrap_or(trimmed);
    if let Ok(mut decision) = serde_json::from_str::<RouterDecision>(candidate) {
        let valid_action = matches!(
            decision.action.as_str(),
            "append_input"
                | "start_thread"
                | "answer_directly"
                | "control"
                | "clarify"
                | "ignore_ambient"
        );
        if valid_action {
            if decision.action == "append_input" && decision.thread_id.is_none() {
                decision.thread_id = focus_thread_id.map(str::to_owned);
            }
            if matches!(decision.action.as_str(), "append_input" | "start_thread")
                && decision
                    .prompt
                    .as_deref()
                    .map(str::trim)
                    .unwrap_or_default()
                    .is_empty()
            {
                decision.prompt = Some(transcript.to_owned());
            }
            return decision;
        }
    }
    RouterDecision {
        action: "answer_directly".to_owned(),
        thread_id: focus_thread_id.map(str::to_owned),
        control_op: None,
        title: None,
        prompt: None,
        reply: truncate_chars(&strip_markdown_for_speech(trimmed), 140),
        confirm_required: false,
        ambient_reason: None,
    }
}

fn extract_json_object(text: &str) -> Option<&str> {
    let start = text.find('{')?;
    let end = text.rfind('}')?;
    (end >= start).then_some(&text[start..=end])
}

pub(super) async fn on_thread_settled(
    state: &AppState,
    user: &User,
    thread: &ThreadView,
    output: &str,
) {
    if !state.voice.has_subscribers(&user.id) {
        return;
    }
    let blocked = thread.display_status == "blocked";
    let priority = if blocked { "P1" } else { "P2" };
    let summary = build_briefing_script(
        state,
        user,
        &thread.title,
        if blocked { "blocked" } else { "settled" },
        output,
    )
    .await;
    let sentences = split_sentences(&summary);
    state.voice.publish(
        &user.id,
        VoiceEvent {
            id: Uuid::new_v4().to_string(),
            event_type: "briefing".to_owned(),
            priority: priority.to_owned(),
            thread_id: Some(thread.id.clone()),
            thread_title: thread.title.clone(),
            blocked,
            summary,
            sentences,
            created_at: now(),
        },
    );
}

pub(super) async fn on_thread_failed(
    state: &AppState,
    user: &User,
    thread: &ThreadView,
    error_message: &str,
) {
    if !state.voice.has_subscribers(&user.id) {
        return;
    }
    let summary = build_briefing_script(state, user, &thread.title, "failed", error_message).await;
    let sentences = split_sentences(&summary);
    state.voice.publish(
        &user.id,
        VoiceEvent {
            id: Uuid::new_v4().to_string(),
            event_type: "briefing".to_owned(),
            priority: "P2".to_owned(),
            thread_id: Some(thread.id.clone()),
            thread_title: thread.title.clone(),
            blocked: false,
            summary,
            sentences,
            created_at: now(),
        },
    );
}

pub(super) async fn on_machine_alert(
    state: &AppState,
    user: &User,
    thread_id: Option<&str>,
    text: &str,
) {
    if !state.voice.has_subscribers(&user.id) {
        return;
    }
    let summary = build_briefing_script(state, user, "终极机器告警", "alert", text).await;
    let sentences = split_sentences(&summary);
    state.voice.publish(
        &user.id,
        VoiceEvent {
            id: Uuid::new_v4().to_string(),
            event_type: "alert".to_owned(),
            priority: "P1".to_owned(),
            thread_id: thread_id.map(str::to_owned),
            thread_title: "终极机器告警".to_owned(),
            blocked: false,
            summary,
            sentences,
            created_at: now(),
        },
    );
}

async fn build_briefing_script(
    state: &AppState,
    user: &User,
    title: &str,
    outcome: &str,
    raw_content: &str,
) -> String {
    let fallback = || {
        let cleaned = strip_markdown_for_speech(raw_content);
        let excerpt = truncate_chars(&cleaned, 110);
        match outcome {
            "blocked" => format!("线程《{title}》需要你决定：{excerpt}"),
            "failed" => format!("线程《{title}》执行失败：{excerpt}"),
            "alert" => format!("终极机器告警：{excerpt}"),
            _ => format!("线程《{title}》已完成：{excerpt}"),
        }
    };

    let Ok((settings, Some(upstream))) = user_db(state, user, false, |connection| {
        Ok((
            build_settings_view(connection)?,
            upstreams::account(connection)?,
        ))
    })
    .await
    else {
        return fallback();
    };
    if settings.effective_router_model.is_empty() {
        return fallback();
    }

    let system_prompt = "You are a concise spoken news anchor for Cybion Voice Desk.\n\
        Rewrite the agent's Markdown report into a natural spoken briefing for headphones.\n\
        Rules:\n\
        - Plain spoken prose only: zero Markdown, zero code blocks, zero URLs, zero file paths unless essential.\n\
        - Length: 40 to 110 Chinese characters (or 20 to 45 English words), matching the input language.\n\
        - Start by naming the thread and its conclusion, then state key numbers/results, and end with the decision needed if blocked.\n\
        - Output ONLY the spoken script.";
    let clipped_input = truncate_chars(raw_content, 4000);
    let user_prompt = format!("Thread: {title}\nOutcome: {outcome}\nContent:\n{clipped_input}");

    match lightweight_responses_text(
        state,
        &upstream,
        &settings.effective_router_model,
        &settings.router_reasoning_effort,
        system_prompt,
        &user_prompt,
    )
    .await
    {
        Ok(script) => {
            let cleaned = strip_markdown_for_speech(&script);
            if cleaned.is_empty() {
                fallback()
            } else {
                truncate_chars(&cleaned, 240)
            }
        }
        Err(error) => {
            tracing::warn!(error = %error.message, "voice briefing rewrite failed; using deterministic fallback");
            fallback()
        }
    }
}

pub(super) fn matches_wake_word(transcript: &str, wake_words: &[String]) -> bool {
    let normalized = transcript.to_lowercase();
    wake_words
        .iter()
        .map(|w| w.trim())
        .filter(|w| !w.is_empty())
        .any(|word| normalized.contains(&word.to_lowercase()))
}

pub(super) fn strip_markdown_for_speech(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut in_code_fence = false;
    for line in input.lines() {
        let trimmed = line.trim();
        if trimmed.starts_with("```") {
            in_code_fence = !in_code_fence;
            continue;
        }
        if in_code_fence {
            continue;
        }
        let stripped = trimmed.trim_start_matches(['#', '>', '-', '*', '+']).trim();
        if stripped.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(stripped);
    }
    let cleaned: String = out
        .chars()
        .filter(|ch| !matches!(ch, '`' | '*' | '_' | '[' | ']' | '|'))
        .collect();
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
}

pub(super) fn split_sentences(text: &str) -> Vec<String> {
    let cleaned = text.trim();
    if cleaned.is_empty() {
        return Vec::new();
    }
    let mut raw_chunks = Vec::new();
    let mut current = String::new();
    for ch in cleaned.chars() {
        if ch == '\n' {
            let trimmed = current.trim();
            if !trimmed.is_empty() {
                raw_chunks.push(trimmed.to_owned());
            }
            current.clear();
            continue;
        }
        current.push(ch);
        if matches!(ch, '。' | '！' | '？' | '；' | '.' | '!' | '?' | ';') {
            let trimmed = current.trim();
            if !trimmed.is_empty() {
                raw_chunks.push(trimmed.to_owned());
            }
            current.clear();
        }
    }
    let tail = current.trim();
    if !tail.is_empty() {
        raw_chunks.push(tail.to_owned());
    }

    let mut merged: Vec<String> = Vec::new();
    for chunk in raw_chunks {
        if let Some(last) = merged.last_mut()
            && (last.chars().count() < 8 || chunk.chars().count() < 8)
            && last.chars().count() + chunk.chars().count() <= 120
        {
            if !last.ends_with(['。', '！', '？', '；', '，']) {
                last.push(' ');
            }
            last.push_str(&chunk);
            continue;
        }
        merged.push(chunk);
    }
    merged
}
