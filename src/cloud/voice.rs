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
const VOICE_MASTER_CONTEXT_ZH: &str = "你是 Cybion 全局语音总控主线程。用户正戴着耳机与你实时语音对话，你的文字回复会被实时切句并合成为语音播报给用户。\n\
请严格遵守以下口语规范：\n\
1. 只输出自然、简练的口语，不要使用 Markdown 标题、表格、代码块、长 URL 或生硬的项目符号；\n\
2. 先用一句话直奔结论，再补关键数字或结果，常规回复控制在 1 到 3 句短句内，除非用户要求详细展开；\n\
3. 你拥有完整的 Cybion 工具和持续多轮记忆：查状态、追问、简短计算直接回答；需要执行耗时任务、改代码或独立调研时，优先用 create_thread 派发后台子线程，并口头告诉用户已经派发；\n\
4. 你默认开启了工作区总控权限（workspace_control）：你可以用 list_workspace_threads 查看全工作区所有线程、用 read_thread 读取任意线程的最近对话与结果、用 control_thread 对任意非自身线程发消息/继续/停止/调预算、用 wait_for_thread 等待其完成，或用 create_thread(detached: true) 新开独立顶层线程；\n\
5. 其他后台线程完成、受阻或终极机器告警后，系统会把播报过的简报以折叠上下文写入本线程，用户追问时请直接基于这些记录回答；\n\
6. 当收到 [语音打断上下文] 时，说明用户在你上一轮播报中途插话：请自然承接用户的插话，不要机械重复用户已经听过的句子；若用户示意继续，则从尚未播出的断点处自然接着说完。";
const VOICE_MASTER_CONTEXT_EN: &str = "You are Cybion's persistent Voice Desk master Thread. The user is wearing headphones and talking to you in real time; your text output is streamed sentence-by-sentence directly into text-to-speech.\n\
Follow these spoken rules strictly:\n\
1. Reply in natural, crisp spoken prose only: zero Markdown headings, tables, code blocks, URLs, or bullet lists.\n\
2. Lead with the conclusion in one short sentence, keeping replies to 1-3 short sentences unless the user asks for details.\n\
3. You have full Cybion tools and multi-turn memory: answer quick questions directly, and delegate heavy or long-running work with create_thread while briefly telling the user.\n\
4. Workspace control is enabled on this Thread by default: use list_workspace_threads to inspect all workspace Threads, read_thread to read any Thread's recent messages, control_thread to message/continue/stop/top_up any non-self Thread, wait_for_thread to wait on it, or create_thread with detached=true for independent top-level Threads.\n\
5. Spoken briefings from other Threads and Ultimate Machine alerts are appended here as folded context so you always remember what was just announced.\n\
6. When a [Voice Interruption Context] note is present, the user stepped in mid-utterance: respond naturally to their interruption without repeating what they already heard, and if they ask you to continue, pick up smoothly from the unspoken remainder.";

/// Per-user SSE subscriber hub for Voice Desk.
type SubscriberMap = HashMap<String, Vec<(u64, mpsc::Sender<VoiceEvent>)>>;

pub(super) struct DeskHub {
    next_id: AtomicU64,
    subscribers: std::sync::Mutex<SubscriberMap>,
    master_threads: std::sync::Mutex<HashMap<String, String>>,
    streamed_turns: std::sync::Mutex<HashMap<String, i64>>,
}

impl DeskHub {
    pub(super) fn new() -> Self {
        Self {
            next_id: AtomicU64::new(1),
            subscribers: std::sync::Mutex::new(HashMap::new()),
            master_threads: std::sync::Mutex::new(HashMap::new()),
            streamed_turns: std::sync::Mutex::new(HashMap::new()),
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
    pub(super) master_thread_id: Option<String>,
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
    master_thread_id: String,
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
            master_thread_id: String::new(),
            updated_at: 0,
        }
    }
}

fn load_stored_settings(connection: &Connection) -> Result<StoredVoiceSettings, ApiError> {
    let row = connection
        .query_row(
            "SELECT stt_model,tts_model,tts_voice,router_model,router_reasoning_effort,presence_mode,wake_words,input_mode,master_thread_id,updated_at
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
                    master_thread_id: row.get(8)?,
                    updated_at: row.get(9)?,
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
        "INSERT INTO voice_settings(id,stt_model,tts_model,tts_voice,router_model,router_reasoning_effort,presence_mode,wake_words,input_mode,master_thread_id,updated_at)
         VALUES(1,?,?,?,?,?,?,?,?,?,?)
         ON CONFLICT(id) DO UPDATE SET
           stt_model=excluded.stt_model,
           tts_model=excluded.tts_model,
           tts_voice=excluded.tts_voice,
           router_model=excluded.router_model,
           router_reasoning_effort=excluded.router_reasoning_effort,
           presence_mode=excluded.presence_mode,
           wake_words=excluded.wake_words,
           input_mode=excluded.input_mode,
           master_thread_id=excluded.master_thread_id,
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
            current.master_thread_id,
            current.updated_at
        ],
    )?;
    Ok(())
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
    let master_thread_id = live_master_thread_id(connection, &stored.master_thread_id)?;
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
        master_thread_id,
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
                    ));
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
        persist_stored_settings(connection, &current)?;
        let view = build_settings_view(connection)?;
        if let Some(master_id) = view.master_thread_id.as_deref()
            && !view.effective_router_model.is_empty()
        {
            connection.execute(
                "UPDATE threads SET model=?, reasoning_effort=?, updated_at=? WHERE id=?",
                params![
                    &view.effective_router_model,
                    &view.router_reasoning_effort,
                    now(),
                    master_id
                ],
            )?;
        }
        Ok(view)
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
    pub(super) threads: Vec<VoiceThreadSummary>,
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
    let (settings, mut master_thread, mut threads) =
        user_db(&state, &identity.user, true, |connection| {
            let settings = build_settings_view(connection)?;
            let master = match settings.master_thread_id.as_deref() {
                Some(id) => load_single_voice_thread(connection, id)?,
                None => None,
            };
            let threads = load_voice_threads(connection, 20)?;
            Ok((settings, master, threads))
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
    for thread in &mut threads {
        if let Some((phase, _since)) = phases.get(&(identity.user.id.clone(), thread.id.clone())) {
            thread.running_summary = Some(phase_label(*phase).to_owned());
        }
    }
    Ok(Json(VoiceDeskStateView {
        settings,
        master_thread,
        threads,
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
        let needs_model_sync = !settings.effective_router_model.is_empty()
            && (existing.model != settings.effective_router_model
                || existing.reasoning_effort != settings.router_reasoning_effort);
        let needs_wc_sync = !existing.workspace_control;
        if needs_model_sync || needs_wc_sync {
            let target_model = if settings.effective_router_model.is_empty() {
                existing.model.clone()
            } else {
                settings.effective_router_model.clone()
            };
            let target_effort = settings.router_reasoning_effort.clone();
            let tid = existing.id.clone();
            let _ = user_db(state, user, false, move |connection| {
                connection.execute(
                    "UPDATE threads SET model=?, reasoning_effort=?, workspace_control=1, updated_at=? WHERE id=?",
                    params![&target_model, &target_effort, now(), &tid],
                )?;
                Ok(())
            })
            .await;
            if needs_model_sync {
                existing.model = settings.effective_router_model.clone();
                existing.reasoning_effort = settings.router_reasoning_effort.clone();
            }
            existing.workspace_control = true;
        }
        state.voice.set_master_thread(&user.id, &existing.id);
        return Ok((existing, settings));
    }

    let is_en = language.is_some_and(|l| l.trim().to_ascii_lowercase().starts_with("en"));
    let title = if is_en { "Voice Desk" } else { "语音总控" };
    let mut create_body = json!({
        "title": title,
        "reasoning_effort": settings.router_reasoning_effort,
        "workspace_control": true,
    });
    if !settings.effective_router_model.is_empty() {
        create_body["model"] = json!(settings.effective_router_model);
    }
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
    let mut focus_thread_id: Option<String> = None;
    let mut presence_override: Option<String> = None;
    let mut hot_window_active = false;
    let mut language: Option<String> = None;
    let mut auto_dispatch = false;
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
            Ok(pair) => pair,
            Err(err) if is_no_speech_asr_error(&err.message) => {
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
                }));
            }
            Err(err) => return Err(err),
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
        }));
    }

    if was_interrupting && is_backchannel_continuation(&transcript) {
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
        }));
    }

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
            master_thread_id: settings.master_thread_id.clone(),
            turn_record_idx: None,
            streaming: false,
        }));
    }

    // Silence unused-variable warning on legacy auto_dispatch multipart flag while
    // keeping multipart compatibility with existing clients.
    let _ = auto_dispatch;

    let (master_thread, _updated_settings) =
        ensure_master_thread(&state, &identity.user, language.as_deref(), false).await?;

    if let Some(focus_id) = focus_thread_id.as_deref()
        && focus_id != master_thread.id
        && let Some(focused) = threads.iter().find(|t| t.id == focus_id)
    {
        let note = format!(
            "[用户当前聚焦线程] 《{}》(id: {}, 状态: {})",
            focused.title, focused.id, focused.display_status
        );
        append_master_context(&state, &identity.user, &note).await;
    }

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
    let req = enqueue_request(
        state.clone(),
        identity.user.clone(),
        master_thread.id.clone(),
        payload,
    )
    .await?;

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

#[allow(dead_code, clippy::too_many_arguments)]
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

/// Real-time sentence-splitting SSE emitter attached to the Voice Master Thread
/// during `consume_response_events`. Pushes spoken sentences to connected Voice
/// Desk clients as soon as each clause completes instead of waiting for the full
/// turn to settle.
pub(super) struct StreamEmitter {
    hub: Arc<DeskHub>,
    user_id: String,
    thread_id: String,
    thread_title: String,
    turn_record_id: i64,
    buffer: String,
    in_code_fence: bool,
}

impl StreamEmitter {
    pub(super) fn maybe_new(
        state: &AppState,
        user_id: &str,
        thread_id: &str,
        thread_title: &str,
        input_record_id: Option<i64>,
    ) -> Option<Self> {
        if !state.voice.has_subscribers(user_id)
            || !state.voice.is_master_thread(user_id, thread_id)
        {
            return None;
        }
        Some(Self {
            hub: Arc::clone(&state.voice),
            user_id: user_id.to_owned(),
            thread_id: thread_id.to_owned(),
            thread_title: thread_title.to_owned(),
            turn_record_id: input_record_id.unwrap_or(0),
            buffer: String::new(),
            in_code_fence: false,
        })
    }

    pub(super) fn on_event(&mut self, event: &crate::responses::ResponseEvent) {
        match event {
            crate::responses::ResponseEvent::OutputTextDelta { delta, .. } => {
                self.push_delta(delta);
            }
            crate::responses::ResponseEvent::OutputItemAdded(item) => {
                if let Some(tool_label) = tool_call_label(item) {
                    self.flush();
                    self.hub.publish(
                        &self.user_id,
                        VoiceEvent {
                            id: Uuid::new_v4().to_string(),
                            event_type: "master_status".to_owned(),
                            priority: "P2".to_owned(),
                            thread_id: Some(self.thread_id.clone()),
                            thread_title: self.thread_title.clone(),
                            turn_id: Some(self.turn_record_id.to_string()),
                            blocked: false,
                            summary: format!("tool:{tool_label}"),
                            sentences: Vec::new(),
                            created_at: now(),
                        },
                    );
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
                turn_id: Some(self.turn_record_id.to_string()),
                blocked: false,
                summary: sentence.clone(),
                sentences: vec![sentence],
                created_at: now(),
            },
        );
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
