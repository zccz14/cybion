//! Voice Desk (`#/voice`): pure-voice command center decoupled into a fast
//! spoken lobby (STT + Voice Router + Voice Briefing + TTS proxy) and standard
//! background Cybion Threads.
//!
//! Economic invariant: when no browser has `#/voice` open for an account
//! (`!state.voice.has_subscribers(&user.id)`), background Thread completions and
//! Ultimate Machine alerts trigger zero Router/Briefing LLM calls and zero TTS
//! calls.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use axum::{
    extract::Multipart,
    response::sse::{Event, KeepAlive, Sse},
};
use tokio::sync::mpsc;

use super::upstreams::Upstream;
use super::*;

const AUDIO_SPEECH_SUFFIX: &str = "/audio/speech";
const AUDIO_VOICES_SUFFIX: &str = "/audio/voices";
const DECISIONS_SUFFIX: &str = "/decisions";
const MAX_VOICE_AUDIO_BYTES: usize = 24 * 1024 * 1024;
const MAX_SPEAK_CHARS: usize = 2000;
const MAX_WAKE_WORDS: usize = 16;
const DEFAULT_WAKE_WORDS: &[&str] = &["Cybion", "赛比翁"];
const DEFAULT_FILLER_DECISION_MODEL: &str = "gemini-decision-1";
const FILLER_DECISION_CONFIDENCE_THRESHOLD: f64 = 0.70;
const FILLER_DECISION_GRACE_MS: u64 = 200;
const FILLER_DECISION_AUDIO_TIMEOUT_SECS: u64 = 8;
const FILLER_DECISION_TEXT_TIMEOUT_MS: u64 = 1500;
const VOICE_MASTER_CONTEXT_ZH: &str = "你是 Cybion 全局语音总控主线程。用户正戴着耳机与你实时语音对话，你的文字回复会被实时切句并合成为语音播报给用户。\n\
请严格遵守以下口语规范：\n\
1. 只输出自然、简练的口语，不要使用 Markdown 标题、表格、代码块、长 URL 或生硬的项目符号；\n\
2. 先用一句话直奔结论，再补关键数字或结果，常规回复控制在 1 到 3 句短句内，除非用户要求详细展开；\n\
3. 你拥有完整的 Cybion 工具和持续多轮记忆：查状态、追问、简短计算直接回答；需要执行耗时任务、改代码或独立调研时，优先用 create_thread 派发后台子线程，并口头告诉用户已经派发；\n\
4. 你默认开启了工作区总控权限（workspace_control）：你可以用 list_workspace_threads 查看全工作区所有线程、用 read_thread 读取任意线程的最近对话与结果、用 control_thread 对任意非自身线程发消息/继续/停止/调预算、用 wait_for_thread 等待其完成，或用 create_thread(detached: true) 新开独立顶层线程；\n\
5. 其他后台线程完成、受阻或终极机器告警后，系统会把播报过的简报以折叠上下文写入本线程，用户追问时请直接基于这些记录回答；\n\
6. 当收到 [语音打断上下文] 时，说明用户在你上一轮播报中途插话：请自然承接用户的插话，不要机械重复用户已经听过的句子；若用户示意继续，则从尚未播出的断点处自然接着说完。\n\
7. 用户的语音已由系统高质量初转写完毕，除非关键专有名词或数字明显听不清导致无法理解，否则直接按转写内容回答，不要重复调用 normai_audio_transcription。";
const VOICE_MASTER_CONTEXT_EN: &str = "You are Cybion's persistent Voice Desk master Thread. The user is wearing headphones and talking to you in real time; your text output is streamed sentence-by-sentence directly into text-to-speech.\n\
Follow these spoken rules strictly:\n\
1. Reply in natural, crisp spoken prose only: zero Markdown headings, tables, code blocks, URLs, or bullet lists.\n\
2. Lead with the conclusion in one short sentence, keeping replies to 1-3 short sentences unless the user asks for details.\n\
3. You have full Cybion tools and multi-turn memory: answer quick questions directly, and delegate heavy or long-running work with create_thread while briefly telling the user.\n\
4. Workspace control is enabled on this Thread by default: use list_workspace_threads to inspect all workspace Threads, read_thread to read any Thread's recent messages, control_thread to message/continue/stop/top_up any non-self Thread, wait_for_thread to wait on it, or create_thread with detached=true for independent top-level Threads.\n\
5. Spoken briefings from other Threads and Ultimate Machine alerts are appended here as folded context so you always remember what was just announced.\n\
6. When a [Voice Interruption Context] note is present, the user stepped in mid-utterance: respond naturally to their interruption without repeating what they already heard, and if they ask you to continue, pick up smoothly from the unspoken remainder.\n\
7. User audio is already transcribed on ingress; answer directly from the transcript and only call normai_audio_transcription when an essential proper noun or number is genuinely garbled.";

/// Per-user SSE subscriber hub for Voice Desk.
type SubscriberMap = HashMap<String, Vec<(u64, mpsc::Sender<VoiceEvent>)>>;

pub(super) struct DeskHub {
    next_id: AtomicU64,
    subscribers: std::sync::Mutex<SubscriberMap>,
    master_threads: std::sync::Mutex<HashMap<String, String>>,
    streamed_turns: std::sync::Mutex<HashMap<String, i64>>,
    pub(super) sessions: super::voice_session::ThreadVoiceHub,
    pub(super) metrics: super::voice_metrics::VoiceMetrics,
}

impl DeskHub {
    pub(super) fn new() -> Self {
        Self {
            next_id: AtomicU64::new(1),
            subscribers: std::sync::Mutex::new(HashMap::new()),
            master_threads: std::sync::Mutex::new(HashMap::new()),
            streamed_turns: std::sync::Mutex::new(HashMap::new()),
            sessions: super::voice_session::ThreadVoiceHub::new(),
            metrics: super::voice_metrics::VoiceMetrics::new(),
        }
    }

    pub(super) fn set_master_thread(&self, user_id: &str, thread_id: &str) {
        let mut map = self
            .master_threads
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if thread_id.trim().is_empty() {
            map.remove(user_id);
        } else {
            map.insert(user_id.to_owned(), thread_id.to_owned());
        }
    }

    pub(super) fn master_thread(&self, user_id: &str) -> Option<String> {
        let map = self
            .master_threads
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        map.get(user_id).cloned()
    }

    pub(super) fn is_master_thread(&self, user_id: &str, thread_id: &str) -> bool {
        let map = self
            .master_threads
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        map.get(user_id).is_some_and(|id| id == thread_id)
    }

    pub(super) fn mark_turn_streamed(&self, user_id: &str, thread_id: &str, turn_id: i64) {
        let mut map = self
            .streamed_turns
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        map.insert(format!("{user_id}:{thread_id}"), turn_id);
    }

    pub(super) fn take_turn_streamed(&self, user_id: &str, thread_id: &str) -> Option<i64> {
        let mut map = self
            .streamed_turns
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        map.remove(&format!("{user_id}:{thread_id}"))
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
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) turn_id: Option<String>,
    pub(super) blocked: bool,
    pub(super) summary: String,
    pub(super) sentences: Vec<String>,
    pub(super) created_at: i64,
}

#[derive(Clone, Debug, Serialize)]
pub(super) struct VoiceSettingsView {
    pub(super) effective_stt_model: String,
    pub(super) tts_model: String,
    pub(super) tts_voice: String,
    pub(super) effective_router_model: String,
    pub(super) router_reasoning_effort: String,
    pub(super) presence_mode: String,
    pub(super) wake_words: Vec<String>,
    pub(super) master_thread_id: Option<String>,
    pub(super) filler_decision_model: String,
    pub(super) norm_configured: bool,
    pub(super) ready: bool,
    pub(super) updated_at: i64,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct UpdateVoiceSettingsInput {
    #[serde(default)]
    pub(super) tts_model: Option<String>,
    #[serde(default)]
    pub(super) tts_voice: Option<String>,
    #[serde(default)]
    pub(super) presence_mode: Option<String>,
    #[serde(default)]
    pub(super) wake_words: Option<Vec<String>>,
    #[serde(default)]
    pub(super) filler_decision_model: Option<String>,
}

#[derive(Clone, Debug)]
struct StoredVoiceSettings {
    tts_model: String,
    tts_voice: String,
    presence_mode: String,
    wake_words: Vec<String>,
    master_thread_id: String,
    filler_decision_model: String,
    updated_at: i64,
}

impl Default for StoredVoiceSettings {
    fn default() -> Self {
        Self {
            tts_model: String::new(),
            tts_voice: String::new(),
            presence_mode: "solo".to_owned(),
            wake_words: DEFAULT_WAKE_WORDS.iter().map(|s| (*s).to_owned()).collect(),
            master_thread_id: String::new(),
            filler_decision_model: DEFAULT_FILLER_DECISION_MODEL.to_owned(),
            updated_at: 0,
        }
    }
}

fn load_stored_settings(connection: &Connection) -> Result<StoredVoiceSettings, ApiError> {
    let row = connection
        .query_row(
            "SELECT tts_model,tts_voice,presence_mode,wake_words,master_thread_id,filler_decision_model,updated_at
             FROM voice_settings WHERE id=1",
            [],
            |row| {
                let wake_json: String = row.get(3)?;
                let wake_words = serde_json::from_str::<Vec<String>>(&wake_json)
                    .unwrap_or_else(|_| DEFAULT_WAKE_WORDS.iter().map(|s| (*s).to_owned()).collect());
                Ok(StoredVoiceSettings {
                    tts_model: row.get(0)?,
                    tts_voice: row.get(1)?,
                    presence_mode: row.get(2)?,
                    wake_words,
                    master_thread_id: row.get(4)?,
                    filler_decision_model: row.get(5)?,
                    updated_at: row.get(6)?,
                })
            },
        )
        .optional()?;
    Ok(row.unwrap_or_default())
}

fn live_master_thread_id(
    connection: &Connection,
    candidate: &str,
) -> Result<Option<String>, ApiError> {
    let trimmed = candidate.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    let exists: bool = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM threads WHERE id=? AND archived_at IS NULL)",
        [trimmed],
        |row| row.get(0),
    )?;
    Ok(exists.then(|| trimmed.to_owned()))
}

fn persist_stored_settings(
    connection: &Connection,
    current: &StoredVoiceSettings,
) -> Result<(), ApiError> {
    let wake_json = serde_json::to_string(&current.wake_words).map_err(ApiError::internal)?;
    connection.execute(
        "INSERT INTO voice_settings(id,tts_model,tts_voice,presence_mode,wake_words,master_thread_id,filler_decision_model,updated_at)
         VALUES(1,?,?,?,?,?,?,?)
         ON CONFLICT(id) DO UPDATE SET
           tts_model=excluded.tts_model,
           tts_voice=excluded.tts_voice,
           presence_mode=excluded.presence_mode,
           wake_words=excluded.wake_words,
           master_thread_id=excluded.master_thread_id,
           filler_decision_model=excluded.filler_decision_model,
           updated_at=excluded.updated_at",
        params![
            current.tts_model,
            current.tts_voice,
            current.presence_mode,
            wake_json,
            current.master_thread_id,
            current.filler_decision_model,
            current.updated_at
        ],
    )?;
    Ok(())
}

/// Immediately mirrors changes made to the built-in `voice` Thread preset onto
/// the currently live Voice Desk master Thread so users do not have to reset
/// their Voice Desk session to adopt a new model, reasoning effort, or STT model.
pub(super) fn sync_master_thread_with_preset(
    connection: &Connection,
    preset: &ThreadSettings,
) -> Result<(), ApiError> {
    let stored = load_stored_settings(connection)?;
    let Some(master_id) = live_master_thread_id(connection, &stored.master_thread_id)? else {
        return Ok(());
    };
    let manuals_json =
        serde_json::to_string(&preset.initial_manual_ids).map_err(ApiError::internal)?;
    connection.execute(
        "UPDATE threads
         SET model=?,
             reasoning_effort=?,
             audio_transcription_model=?,
             max_loaded_manuals=?,
             initial_manual_ids=?,
             budget_usd_nanos=?,
             workspace_control=1,
             preset_name=?,
             updated_at=?
         WHERE id=?",
        params![
            &preset.model,
            &preset.reasoning_effort,
            &preset.audio_transcription_model,
            preset.max_loaded_manuals,
            &manuals_json,
            preset.budget_usd_nanos,
            VOICE_PRESET_NAME,
            now(),
            &master_id
        ],
    )?;
    Ok(())
}

pub(super) fn build_settings_view(connection: &Connection) -> Result<VoiceSettingsView, ApiError> {
    let stored = load_stored_settings(connection)?;
    let voice_preset = load_voice_preset(connection)?;
    let norm_configured = upstreams::has_account(connection)?;
    let effective_stt_model = voice_preset.audio_transcription_model.unwrap_or_default();
    let effective_router_model = voice_preset.model;
    let router_reasoning_effort = voice_preset.reasoning_effort;
    let master_thread_id = live_master_thread_id(connection, &stored.master_thread_id)?;
    let ready = norm_configured
        && !effective_stt_model.is_empty()
        && !stored.tts_model.trim().is_empty()
        && !stored.tts_voice.trim().is_empty();
    Ok(VoiceSettingsView {
        effective_stt_model,
        tts_model: stored.tts_model,
        tts_voice: stored.tts_voice,
        effective_router_model,
        router_reasoning_effort,
        presence_mode: stored.presence_mode,
        wake_words: stored.wake_words,
        master_thread_id,
        filler_decision_model: stored.filler_decision_model,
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
        if let Some(value) = input.tts_model {
            current.tts_model = clean_optional_field(value, "tts_model", 160)?;
        }
        if let Some(value) = input.tts_voice {
            current.tts_voice = clean_optional_field(value, "tts_voice", 160)?;
        }
        if let Some(value) = input.presence_mode {
            match value.trim() {
                "solo" => current.presence_mode = "solo".to_owned(),
                "shared" => current.presence_mode = "shared".to_owned(),
                _ => {
                    return Err(ApiError::bad_request(
                        "presence_mode must be solo or shared",
                    ));
                }
            }
        }
        if let Some(words) = input.wake_words {
            current.wake_words = clean_wake_words(words)?;
        }
        if let Some(value) = input.filler_decision_model {
            current.filler_decision_model =
                clean_optional_field(value, "filler_decision_model", 160)?;
        }
        current.updated_at = now();
        persist_stored_settings(connection, &current)?;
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
    pub(super) master_thread: Option<VoiceThreadSummary>,
}

fn load_single_voice_thread(
    connection: &Connection,
    thread_id: &str,
) -> Result<Option<VoiceThreadSummary>, ApiError> {
    let row = connection
        .query_row(
            "SELECT id, title, status, blocked, updated_at
             FROM threads
             WHERE id=? AND archived_at IS NULL",
            [thread_id],
            |row| {
                let id: String = row.get(0)?;
                let title: String = row.get(1)?;
                let status: String = row.get(2)?;
                let blocked: bool = row.get::<_, i64>(3)? != 0;
                let updated_at: i64 = row.get(4)?;
                Ok((id, title, status, blocked, updated_at))
            },
        )
        .optional()?;
    let Some((id, title, status, blocked, updated_at)) = row else {
        return Ok(None);
    };
    let display_status = if status == "running" {
        "running".to_owned()
    } else if blocked {
        "blocked".to_owned()
    } else {
        status.clone()
    };
    let latest_preview = latest_thread_preview(connection, &id)?;
    Ok(Some(VoiceThreadSummary {
        id,
        title,
        status,
        display_status,
        blocked,
        running_summary: None,
        latest_preview,
        updated_at,
    }))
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

fn phase_label(phase: run_phase::Phase) -> &'static str {
    match phase {
        run_phase::Phase::Kernel => "kernel",
        run_phase::Phase::Inference => "inference",
        run_phase::Phase::Device => "device",
    }
}

pub(super) async fn desk_state(
    State(state): State<AppState>,
    axum::Extension(identity): axum::Extension<Caller>,
) -> Result<Json<VoiceDeskStateView>, ApiError> {
    let (settings, mut master_thread) = user_db(&state, &identity.user, true, |connection| {
        let settings = build_settings_view(connection)?;
        let master = match settings.master_thread_id.as_deref() {
            Some(id) => load_single_voice_thread(connection, id)?,
            None => None,
        };
        Ok((settings, master))
    })
    .await?;
    if let Some(master_id) = settings.master_thread_id.as_deref() {
        state.voice.set_master_thread(&identity.user.id, master_id);
    }
    let phases = state.live_phases().await;
    if let Some(master) = master_thread.as_mut()
        && let Some((phase, _since)) = phases.get(&(identity.user.id.clone(), master.id.clone()))
    {
        master.running_summary = Some(phase_label(*phase).to_owned());
    }
    Ok(Json(VoiceDeskStateView {
        settings,
        master_thread,
    }))
}

pub(super) async fn events(
    State(state): State<AppState>,
    axum::Extension(identity): axum::Extension<Caller>,
) -> Sse<impl futures_util::Stream<Item = Result<Event, Infallible>>> {
    if state.voice.master_thread(&identity.user.id).is_none()
        && let Ok(Some(master_id)) = user_db(&state, &identity.user, false, |connection| {
            let stored = load_stored_settings(connection)?;
            live_master_thread_id(connection, &stored.master_thread_id)
        })
        .await
    {
        state.voice.set_master_thread(&identity.user.id, &master_id);
    }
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
    pub(super) master_thread_id: Option<String>,
    pub(super) turn_record_idx: Option<i64>,
    pub(super) streaming: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) filler_bucket: Option<String>,
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct ResetMasterThreadInput {
    #[serde(default)]
    pub(super) language: Option<String>,
}

#[derive(Debug, Serialize)]
pub(super) struct ResetMasterThreadView {
    pub(super) master_thread: VoiceThreadSummary,
    pub(super) settings: VoiceSettingsView,
}

async fn ensure_master_thread(
    state: &AppState,
    user: &User,
    language: Option<&str>,
    force_new: bool,
) -> Result<(ThreadView, VoiceSettingsView), ApiError> {
    let settings = user_db(state, user, true, |connection| {
        build_settings_view(connection)
    })
    .await?;

    if !force_new
        && let Some(existing_id) = settings.master_thread_id.as_deref()
        && let Ok(mut existing) = read_thread_for(state, user, existing_id.to_owned()).await
        && existing.archived_at.is_none()
    {
        let desired_stt = (!settings.effective_stt_model.is_empty())
            .then(|| settings.effective_stt_model.clone());
        let needs_model_sync = !settings.effective_router_model.is_empty()
            && (existing.model != settings.effective_router_model
                || existing.reasoning_effort != settings.router_reasoning_effort);
        let needs_stt_sync = existing.audio_transcription_model != desired_stt;
        let needs_wc_sync = !existing.workspace_control;
        if needs_model_sync || needs_stt_sync || needs_wc_sync {
            let target_model = if settings.effective_router_model.is_empty() {
                existing.model.clone()
            } else {
                settings.effective_router_model.clone()
            };
            let target_effort = settings.router_reasoning_effort.clone();
            let target_stt = desired_stt.clone();
            let tid = existing.id.clone();
            let _ = user_db(state, user, false, move |connection| {
                connection.execute(
                    "UPDATE threads SET model=?, reasoning_effort=?, audio_transcription_model=?, workspace_control=1, preset_name=?, updated_at=? WHERE id=?",
                    params![&target_model, &target_effort, &target_stt, VOICE_PRESET_NAME, now(), &tid],
                )?;
                Ok(())
            })
            .await;
            if needs_model_sync {
                existing.model = settings.effective_router_model.clone();
                existing.reasoning_effort = settings.router_reasoning_effort.clone();
            }
            if needs_stt_sync {
                existing.audio_transcription_model = desired_stt;
            }
            existing.workspace_control = true;
        }
        state.voice.set_master_thread(&user.id, &existing.id);
        return Ok((existing, settings));
    }

    let is_en = language.is_some_and(|l| l.trim().to_ascii_lowercase().starts_with("en"));
    let title = if is_en { "Voice Desk" } else { "语音总控" };
    let create_body = json!({
        "title": title,
        "preset": VOICE_PRESET_NAME,
        "workspace_control": true,
    });
    let create_input: CreateThreadInput =
        serde_json::from_value(create_body).map_err(ApiError::internal)?;
    let thread = create_thread_for(state, user, create_input, ThreadOrigin::Web).await?;
    let context_text = if is_en {
        VOICE_MASTER_CONTEXT_EN
    } else {
        VOICE_MASTER_CONTEXT_ZH
    };
    let thread_id_for_db = thread.id.clone();
    let updated_settings = user_db(state, user, true, move |connection| {
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        manual_loads::append_opening_injections(&transaction, &thread_id_for_db)?;
        let payload = json!({ "type": "context", "content": context_text });
        persist_history_record(
            &transaction,
            HistoryRecordInsert {
                thread_id: &thread_id_for_db,
                kind: "activity",
                payload: &payload,
                created_at: now(),
            },
        )?;
        let mut stored = load_stored_settings(&transaction)?;
        stored.master_thread_id = thread_id_for_db.clone();
        stored.updated_at = now();
        persist_stored_settings(&transaction, &stored)?;
        let view = build_settings_view(&transaction)?;
        transaction.commit()?;
        Ok(view)
    })
    .await?;
    state.voice.set_master_thread(&user.id, &thread.id);
    Ok((thread, updated_settings))
}

async fn append_master_context(state: &AppState, user: &User, content: &str) {
    let text = content.trim();
    if text.is_empty() {
        return;
    }
    let content_owned = truncate_chars(text, 2000);
    let _ = user_db(state, user, false, move |connection| {
        let stored = load_stored_settings(connection)?;
        let Some(master_id) = live_master_thread_id(connection, &stored.master_thread_id)? else {
            return Ok(());
        };
        let payload = json!({ "type": "context", "content": content_owned });
        persist_history_record(
            connection,
            HistoryRecordInsert {
                thread_id: &master_id,
                kind: "activity",
                payload: &payload,
                created_at: now(),
            },
        )?;
        Ok(())
    })
    .await;
}

pub(super) async fn reset_master_thread(
    State(state): State<AppState>,
    axum::Extension(identity): axum::Extension<Caller>,
    input: Option<Json<ResetMasterThreadInput>>,
) -> Result<Json<ResetMasterThreadView>, ApiError> {
    let lang = input.and_then(|Json(body)| body.language);
    let (thread, settings) =
        ensure_master_thread(&state, &identity.user, lang.as_deref(), true).await?;
    let summary = VoiceThreadSummary {
        id: thread.id,
        title: thread.title,
        status: thread.status,
        display_status: thread.display_status,
        blocked: false,
        running_summary: None,
        latest_preview: String::new(),
        updated_at: thread.updated_at,
    };
    Ok(Json(ResetMasterThreadView {
        master_thread: summary,
        settings,
    }))
}

#[derive(Debug, Serialize)]
pub(super) struct InterruptMasterView {
    pub(super) ok: bool,
    pub(super) cancelled: bool,
    pub(super) thread_id: Option<String>,
}

/// Immediately cancels any in-flight Voice Master Thread inference when the user
/// confirms a barge-in interruption, stopping stale SSE sentences from racing
/// against the user's new spoken turn.
pub(super) async fn interrupt_master_thread(
    State(state): State<AppState>,
    axum::Extension(identity): axum::Extension<Caller>,
) -> Result<Json<InterruptMasterView>, ApiError> {
    let master_id = user_db(&state, &identity.user, false, |connection| {
        let stored = load_stored_settings(connection)?;
        live_master_thread_id(connection, &stored.master_thread_id)
    })
    .await?;
    let Some(thread_id) = master_id else {
        return Ok(Json(InterruptMasterView {
            ok: true,
            cancelled: false,
            thread_id: None,
        }));
    };
    match thread_controls::cancel_for(&state, &identity.user, thread_id.clone()).await {
        Ok(_) => Ok(Json(InterruptMasterView {
            ok: true,
            cancelled: true,
            thread_id: Some(thread_id),
        })),
        Err(error)
            if error.status == StatusCode::CONFLICT || error.status == StatusCode::NOT_FOUND =>
        {
            Ok(Json(InterruptMasterView {
                ok: true,
                cancelled: false,
                thread_id: Some(thread_id),
            }))
        }
        Err(error) => Err(error),
    }
}

fn normalize_spoken_probe(text: &str) -> String {
    text.chars()
        .filter(|ch| {
            !ch.is_whitespace()
                && !matches!(
                    ch,
                    '。' | '，'
                        | '！'
                        | '？'
                        | '、'
                        | '；'
                        | '：'
                        | '…'
                        | '—'
                        | '.'
                        | ','
                        | '!'
                        | '?'
                        | ';'
                        | ':'
                        | '-'
                        | '\''
                        | '"'
                        | '“'
                        | '”'
                        | '（'
                        | '）'
                        | '('
                        | ')'
                        | '~'
                        | '～'
                )
        })
        .flat_map(char::to_lowercase)
        .collect()
}

pub(super) fn is_no_speech_asr_error(message: &str) -> bool {
    let lower = message.to_ascii_lowercase();
    [
        "asr_response_have_no_words",
        "no_words",
        "no words",
        "no_speech",
        "no speech",
        "empty_audio",
        "empty audio",
        "empty_transcript",
        "empty transcript",
        "audio_too_short",
        "audio too short",
        "no_audio_content",
        "no audio content",
        "speech_not_detected",
        "speech not detected",
        "no valid speech",
    ]
    .iter()
    .any(|needle| lower.contains(needle))
}

pub(super) fn is_empty_or_asr_hallucination(transcript: &str) -> bool {
    let normalized = normalize_spoken_probe(transcript);
    if normalized.is_empty() {
        return true;
    }
    const EXACT_HALLUCINATIONS: &[&str] = &[
        "谢谢观看",
        "感谢观看",
        "谢谢收看",
        "感谢收看",
        "请不吝点赞订阅转发打赏支持明镜与点点栏目",
        "请不吝点赞",
        "thankyouforwatching",
        "thanksforwatching",
        "subtitlesby",
        "mbc",
        "ご視聴ありがとうございました",
    ];
    if EXACT_HALLUCINATIONS.contains(&normalized.as_str()) {
        return true;
    }
    normalized.starts_with("字幕由") || normalized.starts_with("subtitlesby")
}

/// Pure backchannel / listener agreement utterances spoken while the assistant is
/// talking. Explicit stop/interrupt words ("等等", "停", "不对", "wait", "stop",
/// "hold on", "no") are deliberately excluded so real interruptions always go through.
pub(super) fn is_backchannel_continuation(transcript: &str) -> bool {
    let normalized = normalize_spoken_probe(transcript);
    if normalized.is_empty() {
        return false;
    }
    const BACKCHANNELS: &[&str] = &[
        // Chinese short listener backchannels & explicit "keep talking" cues
        "嗯",
        "嗯嗯",
        "嗯哼",
        "哦",
        "哦哦",
        "噢",
        "啊",
        "对",
        "对对",
        "对的",
        "好",
        "好的",
        "好呀",
        "行",
        "明白",
        "明白了",
        "了解",
        "知道了",
        "收到",
        "是",
        "是的",
        "没错",
        "继续",
        "继续说",
        "接着说",
        "说下去",
        "然后呢",
        // English short listener backchannels & explicit "keep talking" cues
        "mm",
        "mmm",
        "mmhmm",
        "mhm",
        "uhhuh",
        "yeah",
        "yep",
        "yes",
        "ok",
        "okay",
        "right",
        "sure",
        "gotit",
        "isee",
        "goon",
        "goahead",
        "continue",
        "keepgoing",
    ];
    BACKCHANNELS.contains(&normalized.as_str())
}

pub(super) async fn utterance(
    State(state): State<AppState>,
    axum::Extension(identity): axum::Extension<Caller>,
    mut multipart: Multipart,
) -> Result<Json<UtteranceView>, ApiError> {
    let mut audio_bytes: Option<Vec<u8>> = None;
    let mut audio_media_type = "audio/webm".to_owned();
    let mut text_input: Option<String> = None;
    let mut presence_override: Option<String> = None;
    let mut hot_window_active = false;
    let mut language: Option<String> = None;
    let mut was_interrupting = false;
    let mut interrupted_spoken: Option<String> = None;
    let mut interrupted_unspoken: Option<String> = None;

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
            "was_interrupting" => {
                let value = field.text().await.unwrap_or_default();
                was_interrupting = matches!(value.trim(), "1" | "true" | "yes");
            }
            "interrupted_spoken" => {
                let value = field.text().await.unwrap_or_default();
                let trimmed = value.trim();
                if !trimmed.is_empty() {
                    interrupted_spoken = Some(truncate_chars(trimmed, 1000));
                }
            }
            "interrupted_unspoken" => {
                let value = field.text().await.unwrap_or_default();
                let trimmed = value.trim();
                if !trimmed.is_empty() {
                    interrupted_unspoken = Some(truncate_chars(trimmed, 1000));
                }
            }
            _ => {}
        }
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

    let utterance_started_at = Instant::now();
    let presence_mode = presence_override.unwrap_or_else(|| settings.presence_mode.clone());
    let window_state: &'static str = if presence_mode == "shared" {
        if hot_window_active { "hot" } else { "cold" }
    } else {
        "solo"
    };
    let filler_model = settings.filler_decision_model.trim().to_owned();
    let mut parallel_filler_task: Option<tokio::task::JoinHandle<FillerDecisionRun>> = None;
    let mut stt_ms: Option<u64> = None;

    let (transcript, audio_ref, media_type) = if let Some(bytes) = audio_bytes {
        if settings.effective_stt_model.is_empty() {
            return Err(ApiError::conflict(
                "speech-to-text model must be configured in the voice Thread preset first",
            ));
        }
        let audio_byte_len = bytes.len();
        let reference = objects::put(&state.data_dir, &bytes)?;

        if !was_interrupting
            && !filler_model.is_empty()
            && decision_model_supports_audio(&filler_model)
        {
            let decision_state = build_audio_decision_state(&bytes, &audio_media_type);
            let state_clone = state.clone();
            let upstream_clone = upstream.clone();
            let model_clone = filler_model.clone();
            parallel_filler_task = Some(tokio::spawn(async move {
                decide_voice_filler_measured(
                    &state_clone,
                    &upstream_clone,
                    &model_clone,
                    decision_state,
                    Duration::from_secs(FILLER_DECISION_AUDIO_TIMEOUT_SECS),
                )
                .await
            }));
        }

        let stt_started = Instant::now();
        let (text, _req_id) = match transcribe_audio(
            &state,
            &upstream,
            bytes,
            &audio_media_type,
            &settings.effective_stt_model,
            language.as_deref(),
            None,
        )
        .await
        {
            Ok(pair) => {
                let elapsed = stt_started.elapsed().as_millis() as u64;
                stt_ms = Some(elapsed);
                state.voice.metrics.record_stt(
                    "desk",
                    "ok",
                    window_state,
                    &settings.effective_stt_model,
                    audio_byte_len,
                    elapsed,
                    pair.0.chars().count(),
                );
                pair
            }
            Err(err) if is_no_speech_asr_error(&err.message) => {
                let elapsed = stt_started.elapsed().as_millis() as u64;
                state.voice.metrics.record_stt(
                    "desk",
                    "no_speech",
                    window_state,
                    &settings.effective_stt_model,
                    audio_byte_len,
                    elapsed,
                    0,
                );
                abort_parallel_filler_task(
                    &state.voice.metrics,
                    parallel_filler_task.take(),
                    "desk",
                    &filler_model,
                );
                let action = if was_interrupting {
                    "resume_playback"
                } else {
                    "ignore_ambient"
                };
                return Ok(Json(UtteranceView {
                    transcript: String::new(),
                    audio_ref: Some(reference),
                    media_type: Some(audio_media_type),
                    decision: RouterDecision {
                        action: action.to_owned(),
                        thread_id: None,
                        control_op: None,
                        title: None,
                        prompt: None,
                        reply: String::new(),
                        confirm_required: false,
                        ambient_reason: Some("no_speech_detected".to_owned()),
                    },
                    sentences: Vec::new(),
                    dispatched: false,
                    dispatched_thread_id: None,
                    target_thread_title: None,
                    master_thread_id: settings.master_thread_id.clone(),
                    turn_record_idx: None,
                    streaming: false,
                    filler_bucket: None,
                }));
            }
            Err(err) => {
                let elapsed = stt_started.elapsed().as_millis() as u64;
                state.voice.metrics.record_stt(
                    "desk",
                    "error",
                    window_state,
                    &settings.effective_stt_model,
                    audio_byte_len,
                    elapsed,
                    0,
                );
                abort_parallel_filler_task(
                    &state.voice.metrics,
                    parallel_filler_task.take(),
                    "desk",
                    &filler_model,
                );
                return Err(err);
            }
        };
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

    if is_empty_or_asr_hallucination(&transcript) {
        if window_state == "cold" {
            state.voice.metrics.record_wake_stage(
                &presence_mode,
                window_state,
                "cold_stt_hallucination",
                None,
                None,
                None,
            );
        }
        abort_parallel_filler_task(
            &state.voice.metrics,
            parallel_filler_task.take(),
            "desk",
            &filler_model,
        );
        let action = if was_interrupting {
            "resume_playback"
        } else {
            "ignore_ambient"
        };
        return Ok(Json(UtteranceView {
            transcript,
            audio_ref,
            media_type,
            decision: RouterDecision {
                action: action.to_owned(),
                thread_id: None,
                control_op: None,
                title: None,
                prompt: None,
                reply: String::new(),
                confirm_required: false,
                ambient_reason: Some("empty_or_hallucination".to_owned()),
            },
            sentences: Vec::new(),
            dispatched: false,
            dispatched_thread_id: None,
            target_thread_title: None,
            master_thread_id: settings.master_thread_id.clone(),
            turn_record_idx: None,
            streaming: false,
            filler_bucket: None,
        }));
    }

    if was_interrupting && is_backchannel_continuation(&transcript) {
        abort_parallel_filler_task(
            &state.voice.metrics,
            parallel_filler_task.take(),
            "desk",
            &filler_model,
        );
        return Ok(Json(UtteranceView {
            transcript,
            audio_ref,
            media_type,
            decision: RouterDecision {
                action: "resume_playback".to_owned(),
                thread_id: None,
                control_op: None,
                title: None,
                prompt: None,
                reply: String::new(),
                confirm_required: false,
                ambient_reason: Some("backchannel_continue".to_owned()),
            },
            sentences: Vec::new(),
            dispatched: false,
            dispatched_thread_id: None,
            target_thread_title: None,
            master_thread_id: settings.master_thread_id.clone(),
            turn_record_idx: None,
            streaming: false,
            filler_bucket: None,
        }));
    }

    if presence_mode == "shared" && !hot_window_active {
        let wake_detail =
            super::voice_metrics::evaluate_wake_match(&transcript, &settings.wake_words);
        if !wake_detail.matched {
            state.voice.metrics.record_wake_stage(
                &presence_mode,
                window_state,
                "cold_wake_missing",
                Some(&wake_detail),
                None,
                None,
            );
            abort_parallel_filler_task(
                &state.voice.metrics,
                parallel_filler_task.take(),
                "desk",
                &filler_model,
            );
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
                master_thread_id: settings.master_thread_id.clone(),
                turn_record_idx: None,
                streaming: false,
                filler_bucket: None,
            }));
        }
        state.voice.metrics.record_wake_stage(
            &presence_mode,
            window_state,
            "cold_wake_matched",
            Some(&wake_detail),
            None,
            None,
        );
    } else if presence_mode == "shared" {
        state.voice.metrics.record_wake_stage(
            &presence_mode,
            window_state,
            "hot_window_accepted",
            None,
            None,
            None,
        );
    } else {
        state.voice.metrics.record_wake_stage(
            &presence_mode,
            window_state,
            "solo_accepted",
            None,
            None,
            None,
        );
    }

    let (master_thread, _updated_settings) =
        ensure_master_thread(&state, &identity.user, language.as_deref(), false).await?;

    if was_interrupting && (interrupted_spoken.is_some() || interrupted_unspoken.is_some()) {
        let spoken = interrupted_spoken.as_deref().unwrap_or("");
        let unspoken = interrupted_unspoken.as_deref().unwrap_or("");
        let is_en = language
            .as_deref()
            .is_some_and(|l| l.trim().to_ascii_lowercase().starts_with("en"));
        let note = if is_en {
            format!(
                "[Voice Interruption Context] The user stepped in while you were speaking. Already spoken: \"{}\". Unspoken remainder: \"{}\". Address their interruption naturally without repeating what they already heard; if they ask you to continue, pick up from the unspoken remainder.",
                spoken, unspoken
            )
        } else {
            format!(
                "[语音打断上下文] 你上一轮播报中途被用户插话打断。用户已听到的部分：「{}」；尚未播出的后半段：「{}」。请自然承接用户的插话，不要机械重复用户已经听过的内容；如果用户示意继续，则从尚未播出的断点处自然接着说完。",
                spoken, unspoken
            )
        };
        append_master_context(&state, &identity.user, &note).await;
    }

    let payload =
        build_voice_input_payload(&transcript, audio_ref.as_deref(), media_type.as_deref())?;

    let enqueued_at = Instant::now();
    let (req_res, filler_bucket) = if let Some(handle) = parallel_filler_task.take() {
        let req_res = enqueue_request(
            state.clone(),
            identity.user.clone(),
            master_thread.id.clone(),
            payload,
        )
        .await;
        let run = collect_parallel_filler_run(handle).await;
        record_filler_run(
            &state.voice.metrics,
            "desk",
            "audio_parallel",
            &filler_model,
            &run,
        );
        (req_res, run.bucket)
    } else if !was_interrupting && !filler_model.is_empty() {
        let (req_res, run) = tokio::join!(
            enqueue_request(
                state.clone(),
                identity.user.clone(),
                master_thread.id.clone(),
                payload,
            ),
            decide_voice_filler_measured(
                &state,
                &upstream,
                &filler_model,
                json!(transcript),
                Duration::from_millis(FILLER_DECISION_TEXT_TIMEOUT_MS),
            )
        );
        record_filler_run(
            &state.voice.metrics,
            "desk",
            "text_sync",
            &filler_model,
            &run,
        );
        (req_res, run.bucket)
    } else {
        let branch = if was_interrupting {
            "skipped_interrupting"
        } else {
            "skipped_disabled"
        };
        state
            .voice
            .metrics
            .record_filler_decision(super::voice_metrics::FillerDecisionRecord {
                surface: "desk",
                branch,
                outcome: "skipped",
                bucket: "none",
                model: &filler_model,
                raw_choice: None,
                confidence: None,
                http_status: None,
                latency_ms: None,
                invoked: false,
            });
        let req_res = enqueue_request(
            state.clone(),
            identity.user.clone(),
            master_thread.id.clone(),
            payload,
        )
        .await;
        (req_res, "none")
    };
    let req = req_res?;
    state.voice.metrics.record_turn_enqueued(
        &identity.user.id,
        &master_thread.id,
        req.record_idx,
        "desk",
        utterance_started_at,
        enqueued_at,
        stt_ms,
        filler_bucket,
    );

    let decision = RouterDecision {
        action: "master_thread".to_owned(),
        thread_id: Some(master_thread.id.clone()),
        control_op: None,
        title: Some(master_thread.title.clone()),
        prompt: Some(transcript.clone()),
        reply: String::new(),
        confirm_required: false,
        ambient_reason: None,
    };

    Ok(Json(UtteranceView {
        transcript,
        audio_ref,
        media_type,
        decision,
        sentences: Vec::new(),
        dispatched: true,
        dispatched_thread_id: Some(master_thread.id.clone()),
        target_thread_title: Some(master_thread.title),
        master_thread_id: Some(master_thread.id),
        turn_record_idx: Some(req.record_idx),
        streaming: true,
        filler_bucket: Some(filler_bucket.to_owned()),
    }))
}

pub(super) fn build_voice_input_payload(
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
        // The transcript is already cached in `audio_transcripts` under `reference`,
        // so sending a single `input_audio` part avoids duplicating the user's words
        // in both the Thread UI and the compiled model prompt while keeping 0 extra STT calls.
        Ok(json!({
            "role": "user",
            "content": [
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

pub(super) fn decision_model_supports_audio(model: &str) -> bool {
    let lower = model.trim().to_ascii_lowercase();
    lower.contains("gemini-decision") || lower.contains("clef-omni")
}

pub(super) fn audio_format_from_media_type(media_type: &str) -> String {
    let base = media_type
        .split(';')
        .next()
        .unwrap_or("audio/wav")
        .trim()
        .to_ascii_lowercase();
    match base.as_str() {
        "audio/wav" | "audio/x-wav" | "audio/wave" | "audio/vnd.wave" => "wav".to_owned(),
        "audio/mpeg" | "audio/mp3" => "mp3".to_owned(),
        "audio/webm" => "webm".to_owned(),
        "audio/ogg" => "ogg".to_owned(),
        "audio/mp4" | "audio/m4a" | "audio/x-m4a" => "mp4".to_owned(),
        other => other
            .split('/')
            .nth(1)
            .filter(|sub| !sub.is_empty())
            .unwrap_or("wav")
            .to_owned(),
    }
}

pub(super) fn build_audio_decision_state(bytes: &[u8], media_type: &str) -> Value {
    use base64::Engine as _;
    let encoded = base64::engine::general_purpose::STANDARD.encode(bytes);
    let format = audio_format_from_media_type(media_type);
    // Standard OpenAI/System One `input_audio` part works natively on Norm's
    // `opencode-go` pool AND bridges automatically to `google-gemini` `/v1beta/decisions`.
    json!([
        {
            "type": "input_audio",
            "input_audio": {
                "format": format,
                "data": encoded,
            }
        }
    ])
}

fn build_filler_decision_payload(model: &str, decision_state: Value) -> Value {
    json!({
        "model": model,
        "state": decision_state,
        "questions": {
            "filler": {
                "type": "choice",
                "instructions": "你是语音助手的即时垫音路由器。根据用户刚说完的一句话或语音，决定在主模型开始生成完整回答前，应该播放哪一类极短垫音。",
                "criteria": {
                    "none": "纯打招呼、寒暄、道谢、简单确认，不需要垫音（直接等回答）",
                    "ack_neutral": "补充背景、说明偏好、提供线索或一般陈述，适合极简中性应答（如「收到」「明白」）",
                    "check_lookup": "需要查询状态、搜索信息、查看日志/文件/数据/天气（如「我查一下」「我看一眼」）",
                    "think_analyze": "需要分析原因、对比方案、评估风险、推理思考（如「我想一下」「我分析一下」）",
                    "execute_action": "要求执行具体操作、改代码、合并、发版、删除、创建任务（如「好的，我来处理」「这就办」）"
                }
            }
        }
    })
}

#[derive(Clone, Debug)]
pub(super) struct FillerDecisionRun {
    pub(super) outcome: &'static str,
    pub(super) bucket: &'static str,
    pub(super) raw_choice: Option<String>,
    pub(super) confidence: Option<f64>,
    pub(super) http_status: Option<u16>,
    pub(super) latency_ms: u64,
}

pub(super) fn parse_filler_decision_detail(body: &Value) -> FillerDecisionRun {
    let Some(answer) = body
        .get("answers")
        .and_then(|answers| answers.get("filler"))
    else {
        return FillerDecisionRun {
            outcome: "decode_error",
            bucket: "none",
            raw_choice: None,
            confidence: None,
            http_status: Some(200),
            latency_ms: 0,
        };
    };
    let Some(choice) = answer.get("choice").and_then(Value::as_str) else {
        return FillerDecisionRun {
            outcome: "decode_error",
            bucket: "none",
            raw_choice: None,
            confidence: None,
            http_status: Some(200),
            latency_ms: 0,
        };
    };
    let trimmed_choice = choice.trim();
    let bucket = match trimmed_choice {
        "none" => "none",
        "ack_neutral" => "ack_neutral",
        "check_lookup" => "check_lookup",
        "think_analyze" => "think_analyze",
        "execute_action" => "execute_action",
        _ => {
            return FillerDecisionRun {
                outcome: "decode_error",
                bucket: "none",
                raw_choice: Some(truncate_chars(trimmed_choice, 40)),
                confidence: None,
                http_status: Some(200),
                latency_ms: 0,
            };
        }
    };
    let confidence = answer
        .get("confidence")
        .and_then(Value::as_f64)
        .or_else(|| {
            answer
                .get("probabilities")
                .and_then(|probs| probs.get(bucket))
                .and_then(Value::as_f64)
        })
        .unwrap_or(0.0);
    if bucket == "none" {
        return FillerDecisionRun {
            outcome: "model_none",
            bucket: "none",
            raw_choice: Some("none".to_owned()),
            confidence: confidence.is_finite().then_some(confidence),
            http_status: Some(200),
            latency_ms: 0,
        };
    }
    if !confidence.is_finite() || confidence < FILLER_DECISION_CONFIDENCE_THRESHOLD {
        return FillerDecisionRun {
            outcome: "low_confidence",
            bucket: "none",
            raw_choice: Some(bucket.to_owned()),
            confidence: confidence.is_finite().then_some(confidence),
            http_status: Some(200),
            latency_ms: 0,
        };
    }
    FillerDecisionRun {
        outcome: "ok",
        bucket,
        raw_choice: Some(bucket.to_owned()),
        confidence: Some(confidence),
        http_status: Some(200),
        latency_ms: 0,
    }
}

#[cfg(test)]
pub(super) fn parse_filler_decision_bucket(body: &Value) -> &'static str {
    parse_filler_decision_detail(body).bucket
}

pub(super) fn record_filler_run(
    metrics: &super::voice_metrics::VoiceMetrics,
    surface: &'static str,
    branch: &'static str,
    model: &str,
    run: &FillerDecisionRun,
) {
    metrics.record_filler_decision(super::voice_metrics::FillerDecisionRecord {
        surface,
        branch,
        outcome: run.outcome,
        bucket: run.bucket,
        model,
        raw_choice: run.raw_choice.as_deref(),
        confidence: run.confidence,
        http_status: run.http_status,
        latency_ms: Some(run.latency_ms),
        invoked: true,
    });
}

pub(super) fn abort_parallel_filler_task(
    metrics: &super::voice_metrics::VoiceMetrics,
    handle: Option<tokio::task::JoinHandle<FillerDecisionRun>>,
    surface: &'static str,
    model: &str,
) {
    if let Some(task) = handle {
        task.abort();
        metrics.record_filler_decision(super::voice_metrics::FillerDecisionRecord {
            surface,
            branch: "aborted_before_dispatch",
            outcome: "aborted",
            bucket: "none",
            model,
            raw_choice: None,
            confidence: None,
            http_status: None,
            latency_ms: None,
            invoked: true,
        });
    }
}

pub(super) async fn collect_parallel_filler_run(
    mut handle: tokio::task::JoinHandle<FillerDecisionRun>,
) -> FillerDecisionRun {
    let waited = Instant::now();
    match tokio::time::timeout(Duration::from_millis(FILLER_DECISION_GRACE_MS), &mut handle).await {
        Ok(Ok(run)) => run,
        Ok(Err(_)) => FillerDecisionRun {
            outcome: "task_join_error",
            bucket: "none",
            raw_choice: None,
            confidence: None,
            http_status: None,
            latency_ms: waited.elapsed().as_millis() as u64,
        },
        Err(_) => {
            handle.abort();
            FillerDecisionRun {
                outcome: "grace_timeout",
                bucket: "none",
                raw_choice: None,
                confidence: None,
                http_status: None,
                latency_ms: FILLER_DECISION_GRACE_MS,
            }
        }
    }
}

pub(super) async fn decide_voice_filler_measured(
    state: &AppState,
    upstream: &Upstream,
    model: &str,
    decision_state: Value,
    timeout: Duration,
) -> FillerDecisionRun {
    let started = Instant::now();
    let payload = build_filler_decision_payload(model, decision_state);
    let url = format!(
        "{}{}",
        upstream.base_url.trim_end_matches('/'),
        DECISIONS_SUFFIX
    );
    let response = match state
        .client
        .post(url)
        .bearer_auth(upstream.api_key.as_str())
        .header("originator", CYBION_ORIGINATOR)
        .header(SESSION_ID_HEADER, Uuid::new_v4().to_string())
        .json(&payload)
        .timeout(timeout)
        .send()
        .await
    {
        Ok(resp) => resp,
        Err(error) => {
            let outcome = if error.is_timeout() {
                "request_timeout"
            } else {
                "network_error"
            };
            return FillerDecisionRun {
                outcome,
                bucket: "none",
                raw_choice: None,
                confidence: None,
                http_status: None,
                latency_ms: started.elapsed().as_millis() as u64,
            };
        }
    };
    let status = response.status();
    if !status.is_success() {
        return FillerDecisionRun {
            outcome: "http_error",
            bucket: "none",
            raw_choice: None,
            confidence: None,
            http_status: Some(status.as_u16()),
            latency_ms: started.elapsed().as_millis() as u64,
        };
    }
    match response.json::<Value>().await {
        Ok(body) => {
            let mut parsed = parse_filler_decision_detail(&body);
            parsed.latency_ms = started.elapsed().as_millis() as u64;
            parsed
        }
        Err(_) => FillerDecisionRun {
            outcome: "decode_error",
            bucket: "none",
            raw_choice: None,
            confidence: None,
            http_status: Some(status.as_u16()),
            latency_ms: started.elapsed().as_millis() as u64,
        },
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

/// Real-time sentence-splitting SSE emitter attached to the Voice Master Thread
/// during `consume_response_events`. Pushes spoken sentences to connected Voice
/// Desk clients as soon as each clause completes instead of waiting for the full
/// turn to settle.
pub(super) struct StreamEmitter {
    state: AppState,
    user: User,
    hub: Arc<DeskHub>,
    user_id: String,
    thread_id: String,
    thread_title: String,
    turn_record_id: i64,
    emit_desk: bool,
    emit_session: bool,
    buffer: String,
    in_code_fence: bool,
}

impl StreamEmitter {
    pub(super) fn maybe_new(
        state: &AppState,
        user: &User,
        thread_id: &str,
        thread_title: &str,
        input_record_id: Option<i64>,
    ) -> Option<Self> {
        let emit_desk = state.voice.has_subscribers(&user.id)
            && state.voice.is_master_thread(&user.id, thread_id);
        let emit_session = state.voice.sessions.has_subscribers(&user.id, thread_id);
        if !emit_desk && !emit_session {
            return None;
        }
        Some(Self {
            state: state.clone(),
            user: user.clone(),
            hub: Arc::clone(&state.voice),
            user_id: user.id.clone(),
            thread_id: thread_id.to_owned(),
            thread_title: thread_title.to_owned(),
            turn_record_id: input_record_id.unwrap_or(0),
            emit_desk,
            emit_session,
            buffer: String::new(),
            in_code_fence: false,
        })
    }

    pub(super) fn on_event(&mut self, event: &crate::responses::ResponseEvent) {
        match event {
            crate::responses::ResponseEvent::OutputTextDelta { delta, .. } => {
                if !delta.trim().is_empty() {
                    self.hub.metrics.record_turn_first_token(
                        &self.user_id,
                        &self.thread_id,
                        self.turn_record_id,
                    );
                }
                self.push_delta(delta);
            }
            crate::responses::ResponseEvent::OutputItemAdded(item) => {
                if let Some(tool_label) = tool_call_label(item) {
                    self.flush();
                    let turn_id = self.turn_record_id.to_string();
                    if self.emit_desk {
                        self.hub.publish(
                            &self.user_id,
                            VoiceEvent {
                                id: Uuid::new_v4().to_string(),
                                event_type: "master_status".to_owned(),
                                priority: "P2".to_owned(),
                                thread_id: Some(self.thread_id.clone()),
                                thread_title: self.thread_title.clone(),
                                turn_id: Some(turn_id.clone()),
                                blocked: false,
                                summary: format!("tool:{tool_label}"),
                                sentences: Vec::new(),
                                created_at: now(),
                            },
                        );
                    }
                    if self.emit_session {
                        super::voice_session::push_tool_working(
                            &self.state,
                            &self.user,
                            &self.thread_id,
                            &turn_id,
                        );
                    }
                }
            }
            _ => {}
        }
    }

    pub(super) fn push_delta(&mut self, delta: &str) {
        if delta.is_empty() {
            return;
        }
        self.buffer.push_str(delta);
        self.drain_complete_sentences();
    }

    pub(super) fn flush(&mut self) {
        if self.buffer.trim().is_empty() {
            self.buffer.clear();
            return;
        }
        let remainder = std::mem::take(&mut self.buffer);
        if self.in_code_fence {
            return;
        }
        let cleaned = strip_markdown_for_speech(&remainder);
        if !cleaned.is_empty() {
            self.emit_sentence(cleaned);
        }
    }

    fn drain_complete_sentences(&mut self) {
        loop {
            if let Some(fence_pos) = self.buffer.find("```") {
                let before = self.buffer[..fence_pos].to_owned();
                let after = self.buffer[fence_pos + 3..].to_owned();
                if !self.in_code_fence {
                    let cleaned = strip_markdown_for_speech(&before);
                    if !cleaned.is_empty() {
                        self.emit_sentence(cleaned);
                    }
                }
                self.in_code_fence = !self.in_code_fence;
                self.buffer = after;
                continue;
            }
            if self.in_code_fence {
                // Discard buffered code body while inside a fenced block.
                if self.buffer.len() > 8 {
                    let keep_from = self.buffer.len().saturating_sub(2);
                    let keep = self.buffer[keep_from..].to_owned();
                    self.buffer = keep;
                }
                break;
            }
            let Some(cut_byte) = find_stream_sentence_cut(&self.buffer) else {
                break;
            };
            let head = self.buffer[..cut_byte].to_owned();
            let tail = self.buffer[cut_byte..].to_owned();
            self.buffer = tail;
            let cleaned = strip_markdown_for_speech(&head);
            if !cleaned.is_empty() {
                self.emit_sentence(cleaned);
            }
        }
    }

    fn emit_sentence(&self, sentence: String) {
        self.hub.metrics.record_turn_first_sentence(
            &self.user_id,
            &self.thread_id,
            self.turn_record_id,
        );
        let turn_id = self.turn_record_id.to_string();
        if self.emit_desk {
            self.hub
                .mark_turn_streamed(&self.user_id, &self.thread_id, self.turn_record_id);
            self.hub.publish(
                &self.user_id,
                VoiceEvent {
                    id: Uuid::new_v4().to_string(),
                    event_type: "master_sentence".to_owned(),
                    priority: "P1".to_owned(),
                    thread_id: Some(self.thread_id.clone()),
                    thread_title: self.thread_title.clone(),
                    turn_id: Some(turn_id.clone()),
                    blocked: false,
                    summary: sentence.clone(),
                    sentences: vec![sentence.clone()],
                    created_at: now(),
                },
            );
        }
        if self.emit_session {
            super::voice_session::push_stream_sentence(
                &self.state,
                &self.user,
                &self.thread_id,
                &turn_id,
                sentence,
            );
        }
    }
}

fn tool_call_label(item: &crate::responses::ResponseItem) -> Option<String> {
    match item {
        crate::responses::ResponseItem::FunctionCall(call) => Some(call.name.clone()),
        crate::responses::ResponseItem::CustomToolCall(call) => Some(call.name.clone()),
        crate::responses::ResponseItem::LocalShellCall(_) => Some("bash".to_owned()),
        crate::responses::ResponseItem::WebSearchCall(_) => Some("web_search".to_owned()),
        crate::responses::ResponseItem::ImageGenerationCall(_) => {
            Some("image_generation".to_owned())
        }
        _ => None,
    }
}

pub(super) fn find_stream_sentence_cut(buffer: &str) -> Option<usize> {
    let chars: Vec<(usize, char)> = buffer.char_indices().collect();
    for (idx, (byte_idx, ch)) in chars.iter().enumerate() {
        let next_byte = byte_idx + ch.len_utf8();
        if matches!(ch, '。' | '！' | '？' | '；' | '!' | '?' | ';' | '\n') {
            return Some(next_byte);
        }
        if *ch == '.' {
            let prev_digit = idx > 0 && chars[idx - 1].1.is_ascii_digit();
            let next_char = chars.get(idx + 1).map(|(_, c)| *c);
            let next_digit = next_char.is_some_and(|c| c.is_ascii_digit());
            if prev_digit && next_digit {
                continue;
            }
            if next_char.is_some_and(|c| c.is_whitespace()) {
                return Some(next_byte);
            }
        }
        // Soft clause break for long streaming sentences so TTS starts early.
        if idx >= 48 && matches!(ch, '，' | ',') {
            return Some(next_byte);
        }
    }
    None
}

async fn is_master_thread_for_user(state: &AppState, user: &User, thread_id: &str) -> bool {
    if state.voice.is_master_thread(&user.id, thread_id) {
        return true;
    }
    if let Ok(Some(master_id)) = user_db(state, user, false, |connection| {
        let stored = load_stored_settings(connection)?;
        live_master_thread_id(connection, &stored.master_thread_id)
    })
    .await
    {
        state.voice.set_master_thread(&user.id, &master_id);
        return master_id == thread_id;
    }
    false
}

pub(super) async fn on_thread_settled(
    state: &AppState,
    user: &User,
    thread: &ThreadView,
    output: &str,
) {
    if state.voice.sessions.has_subscribers(&user.id, &thread.id) {
        super::voice_session::on_thread_settled(state, user, thread, output);
    }
    if !state.voice.has_subscribers(&user.id) {
        return;
    }
    if is_master_thread_for_user(state, user, &thread.id).await {
        let streamed_turn = state.voice.take_turn_streamed(&user.id, &thread.id);
        let cleaned = strip_markdown_for_speech(output);
        let fallback_sentences = if streamed_turn.is_none() && !cleaned.is_empty() {
            split_sentences(&cleaned)
        } else {
            Vec::new()
        };
        state.voice.publish(
            &user.id,
            VoiceEvent {
                id: Uuid::new_v4().to_string(),
                event_type: "master_done".to_owned(),
                priority: "P1".to_owned(),
                thread_id: Some(thread.id.clone()),
                thread_title: thread.title.clone(),
                turn_id: streamed_turn.map(|id| id.to_string()),
                blocked: thread.display_status == "blocked",
                summary: truncate_chars(&cleaned, 400),
                sentences: fallback_sentences,
                created_at: now(),
            },
        );
        return;
    }
    let blocked = thread.display_status == "blocked";
    let priority = if blocked { "P1" } else { "P2" };
    let outcome = if blocked { "blocked" } else { "settled" };
    let summary = build_briefing_script(state, user, &thread.title, outcome, output).await;
    let sentences = split_sentences(&summary);
    state.voice.publish(
        &user.id,
        VoiceEvent {
            id: Uuid::new_v4().to_string(),
            event_type: "briefing".to_owned(),
            priority: priority.to_owned(),
            thread_id: Some(thread.id.clone()),
            thread_title: thread.title.clone(),
            turn_id: None,
            blocked,
            summary: summary.clone(),
            sentences,
            created_at: now(),
        },
    );
    let context_note = format!(
        "[语音简报已播报] 线程《{}》(id: {}, 状态: {})：{}",
        thread.title, thread.id, outcome, summary
    );
    append_master_context(state, user, &context_note).await;
}

pub(super) async fn on_thread_failed(
    state: &AppState,
    user: &User,
    thread: &ThreadView,
    error_message: &str,
) {
    if state.voice.sessions.has_subscribers(&user.id, &thread.id) {
        super::voice_session::on_thread_failed(state, user, thread, error_message);
    }
    if !state.voice.has_subscribers(&user.id) {
        return;
    }
    if is_master_thread_for_user(state, user, &thread.id).await {
        let streamed_turn = state.voice.take_turn_streamed(&user.id, &thread.id);
        let fallback = format!(
            "主线程执行遇到问题：{}",
            truncate_chars(&strip_markdown_for_speech(error_message), 120)
        );
        state.voice.publish(
            &user.id,
            VoiceEvent {
                id: Uuid::new_v4().to_string(),
                event_type: "master_done".to_owned(),
                priority: "P1".to_owned(),
                thread_id: Some(thread.id.clone()),
                thread_title: thread.title.clone(),
                turn_id: streamed_turn.map(|id| id.to_string()),
                blocked: false,
                summary: fallback.clone(),
                sentences: if streamed_turn.is_none() {
                    split_sentences(&fallback)
                } else {
                    Vec::new()
                },
                created_at: now(),
            },
        );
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
            turn_id: None,
            blocked: false,
            summary: summary.clone(),
            sentences,
            created_at: now(),
        },
    );
    let context_note = format!(
        "[语音简报已播报] 线程《{}》(id: {}, 状态: failed)：{}",
        thread.title, thread.id, summary
    );
    append_master_context(state, user, &context_note).await;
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
            turn_id: None,
            blocked: false,
            summary: summary.clone(),
            sentences,
            created_at: now(),
        },
    );
    let context_note = format!("[终极机器告警已播报] {summary}");
    append_master_context(state, user, &context_note).await;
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

#[cfg(test)]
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
