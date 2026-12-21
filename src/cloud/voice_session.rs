//! Thread-scoped black-box voice dialogue API (`/api/threads/{id}/voice/*`).
//!
//! External callers only need two steps:
//! 1. Create (or pick) any Cybion Thread (`POST /api/threads`, e.g. `preset: "voice"`);
//! 2. Talk continuously over that Thread via `GET /events`, `POST /utterance`,
//!    and `POST /interrupt`.
//!
//! Speech-to-text, the parallel filler decision model, backchannel filler audio
//! caching, real-time sentence splitting, ordered concurrent TTS synthesis, and
//! barge-in cancellation are completely encapsulated inside Cybion.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::Instant;

use axum::{
    extract::{Multipart, Path as AxumPath, Query},
    response::sse::{Event, KeepAlive, Sse},
};
use tokio::sync::{mpsc, oneshot};

use super::upstreams::Upstream;
use super::voice;
use super::*;

const MAX_FILLER_CACHE_ENTRIES: usize = 256;
const WORKING_FILLER_COOLDOWN: Duration = Duration::from_millis(4500);
const AUDIO_SPEECH_SUFFIX: &str = "/audio/speech";

#[derive(Clone, Debug, Serialize)]
pub(super) struct ThreadVoiceEvent {
    pub(super) id: String,
    pub(super) event_type: String,
    pub(super) thread_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) turn_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) seq: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) state: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) audio_base64: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) media_type: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) blocked: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) message: Option<String>,
    pub(super) created_at: i64,
}

#[derive(Debug, Serialize)]
pub(super) struct ThreadUtteranceView {
    pub(super) accepted: bool,
    pub(super) resumed_playback: bool,
    pub(super) ignored: bool,
    pub(super) transcript: String,
    pub(super) thread_id: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) turn_id: Option<String>,
}

#[derive(Debug, Serialize)]
pub(super) struct ThreadInterruptView {
    pub(super) ok: bool,
    pub(super) cancelled: bool,
    pub(super) thread_id: String,
}

#[derive(Debug, Default, Deserialize)]
pub(super) struct ThreadEventsQuery {
    #[serde(default)]
    pub(super) language: Option<String>,
}

#[derive(Clone)]
struct CachedAudio {
    audio_base64: String,
    media_type: String,
}

enum PipelineCommand {
    ReadyAudio {
        text: String,
        audio_base64: Option<String>,
        media_type: Option<String>,
        is_filler: bool,
    },
    PendingAudio {
        text: String,
        rx: oneshot::Receiver<Option<(String, String)>>,
        is_filler: bool,
        filler_bucket: &'static str,
    },
    Finish {
        done: ThreadVoiceEvent,
    },
}

struct ActiveTurnPipeline {
    turn_id: String,
    cancel: Arc<AtomicBool>,
    tx: mpsc::UnboundedSender<PipelineCommand>,
    streamed_answer: bool,
}

struct ThreadSessionState {
    language: String,
    active_turn: Option<ActiveTurnPipeline>,
    last_working_filler_at: Option<Instant>,
    filler_cursor: u64,
}

impl Default for ThreadSessionState {
    fn default() -> Self {
        Self {
            language: "zh".to_owned(),
            active_turn: None,
            last_working_filler_at: None,
            filler_cursor: 0,
        }
    }
}

type ThreadSubscriberMap = HashMap<(String, String), Vec<(u64, mpsc::Sender<ThreadVoiceEvent>)>>;

pub(super) struct ThreadVoiceHub {
    next_id: AtomicU64,
    subscribers: std::sync::Mutex<ThreadSubscriberMap>,
    sessions: std::sync::Mutex<HashMap<(String, String), ThreadSessionState>>,
    filler_cache: std::sync::Mutex<HashMap<String, CachedAudio>>,
}

pub(super) struct ThreadSubscriptionGuard {
    user_id: String,
    thread_id: String,
    subscriber_id: u64,
}

#[cfg(test)]
impl ThreadSubscriptionGuard {
    pub(super) fn subscriber_id_for_test(&self) -> u64 {
        self.subscriber_id
    }
}

impl ThreadVoiceHub {
    pub(super) fn new() -> Self {
        Self {
            next_id: AtomicU64::new(1),
            subscribers: std::sync::Mutex::new(HashMap::new()),
            sessions: std::sync::Mutex::new(HashMap::new()),
            filler_cache: std::sync::Mutex::new(HashMap::new()),
        }
    }

    pub(super) fn subscribe(
        &self,
        user_id: &str,
        thread_id: &str,
        language: &str,
    ) -> (mpsc::Receiver<ThreadVoiceEvent>, ThreadSubscriptionGuard) {
        let id = self.next_id.fetch_add(1, Ordering::Relaxed);
        let (tx, rx) = mpsc::channel(128);
        let key = (user_id.to_owned(), thread_id.to_owned());
        {
            let mut map = self.subscribers.lock().unwrap_or_else(|p| p.into_inner());
            map.entry(key.clone()).or_default().push((id, tx));
        }
        {
            let mut sessions = self.sessions.lock().unwrap_or_else(|p| p.into_inner());
            let entry = sessions.entry(key).or_default();
            entry.language = normalize_voice_language(Some(language));
        }
        (
            rx,
            ThreadSubscriptionGuard {
                user_id: user_id.to_owned(),
                thread_id: thread_id.to_owned(),
                subscriber_id: id,
            },
        )
    }

    pub(super) fn unsubscribe(&self, user_id: &str, thread_id: &str, subscriber_id: u64) {
        let key = (user_id.to_owned(), thread_id.to_owned());
        let empty = {
            let mut map = self.subscribers.lock().unwrap_or_else(|p| p.into_inner());
            if let Some(list) = map.get_mut(&key) {
                list.retain(|(id, _)| *id != subscriber_id);
                if list.is_empty() {
                    map.remove(&key);
                    true
                } else {
                    false
                }
            } else {
                true
            }
        };
        if empty {
            self.cancel_active_turn(user_id, thread_id);
        }
    }

    pub(super) fn has_subscribers(&self, user_id: &str, thread_id: &str) -> bool {
        let key = (user_id.to_owned(), thread_id.to_owned());
        let mut map = self.subscribers.lock().unwrap_or_else(|p| p.into_inner());
        let Some(list) = map.get_mut(&key) else {
            return false;
        };
        list.retain(|(_, sender)| !sender.is_closed());
        if list.is_empty() {
            map.remove(&key);
            return false;
        }
        true
    }

    pub(super) fn publish(&self, user_id: &str, thread_id: &str, event: ThreadVoiceEvent) {
        let key = (user_id.to_owned(), thread_id.to_owned());
        let mut map = self.subscribers.lock().unwrap_or_else(|p| p.into_inner());
        let Some(list) = map.get_mut(&key) else {
            return;
        };
        list.retain(|(_, sender)| match sender.try_send(event.clone()) {
            Ok(()) => true,
            Err(mpsc::error::TrySendError::Full(_)) => true,
            Err(mpsc::error::TrySendError::Closed(_)) => false,
        });
        if list.is_empty() {
            map.remove(&key);
        }
    }

    fn set_language(&self, user_id: &str, thread_id: &str, language: &str) {
        let key = (user_id.to_owned(), thread_id.to_owned());
        let mut sessions = self.sessions.lock().unwrap_or_else(|p| p.into_inner());
        let entry = sessions.entry(key).or_default();
        entry.language = normalize_voice_language(Some(language));
    }

    fn language_for(&self, user_id: &str, thread_id: &str) -> String {
        let key = (user_id.to_owned(), thread_id.to_owned());
        let sessions = self.sessions.lock().unwrap_or_else(|p| p.into_inner());
        sessions
            .get(&key)
            .map(|entry| entry.language.clone())
            .unwrap_or_else(|| "zh".to_owned())
    }

    fn next_filler_phrase(
        &self,
        user_id: &str,
        thread_id: &str,
        bucket: &str,
    ) -> Option<&'static str> {
        let key = (user_id.to_owned(), thread_id.to_owned());
        let mut sessions = self.sessions.lock().unwrap_or_else(|p| p.into_inner());
        let entry = sessions.entry(key).or_default();
        let phrases = filler_phrases(&entry.language, bucket)?;
        if phrases.is_empty() {
            return None;
        }
        let idx = (entry.filler_cursor as usize) % phrases.len();
        entry.filler_cursor = entry.filler_cursor.wrapping_add(1);
        Some(phrases[idx])
    }

    fn allow_working_filler(&self, user_id: &str, thread_id: &str) -> bool {
        let key = (user_id.to_owned(), thread_id.to_owned());
        let mut sessions = self.sessions.lock().unwrap_or_else(|p| p.into_inner());
        let entry = sessions.entry(key).or_default();
        let now_instant = Instant::now();
        if let Some(last) = entry.last_working_filler_at
            && now_instant.duration_since(last) < WORKING_FILLER_COOLDOWN
        {
            return false;
        }
        entry.last_working_filler_at = Some(now_instant);
        true
    }

    fn get_cached_filler(&self, key: &str) -> Option<CachedAudio> {
        let cache = self.filler_cache.lock().unwrap_or_else(|p| p.into_inner());
        cache.get(key).cloned()
    }

    fn put_cached_filler(&self, key: String, audio: CachedAudio) {
        let mut cache = self.filler_cache.lock().unwrap_or_else(|p| p.into_inner());
        if cache.len() >= MAX_FILLER_CACHE_ENTRIES
            && let Some(evict) = cache.keys().next().cloned()
        {
            cache.remove(&evict);
        }
        cache.insert(key, audio);
    }

    pub(super) fn cancel_active_turn(&self, user_id: &str, thread_id: &str) -> bool {
        let key = (user_id.to_owned(), thread_id.to_owned());
        let mut sessions = self.sessions.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(session) = sessions.get_mut(&key)
            && let Some(turn) = session.active_turn.take()
        {
            turn.cancel.store(true, Ordering::SeqCst);
            return true;
        }
        false
    }

    fn start_or_get_turn(
        &self,
        hub: Arc<voice::DeskHub>,
        user_id: &str,
        thread_id: &str,
        turn_id: &str,
        reset_if_same: bool,
    ) -> (mpsc::UnboundedSender<PipelineCommand>, Arc<AtomicBool>) {
        let key = (user_id.to_owned(), thread_id.to_owned());
        let mut sessions = self.sessions.lock().unwrap_or_else(|p| p.into_inner());
        let session = sessions.entry(key).or_default();

        if !reset_if_same
            && let Some(existing) = session.active_turn.as_ref()
            && existing.turn_id == turn_id
            && !existing.cancel.load(Ordering::SeqCst)
        {
            return (existing.tx.clone(), Arc::clone(&existing.cancel));
        }

        if let Some(old) = session.active_turn.take() {
            old.cancel.store(true, Ordering::SeqCst);
        }

        let (tx, mut rx) = mpsc::unbounded_channel::<PipelineCommand>();
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_worker = Arc::clone(&cancel);
        let user_owned = user_id.to_owned();
        let thread_owned = thread_id.to_owned();
        let turn_owned = turn_id.to_owned();

        tokio::spawn(async move {
            let mut seq: u64 = 0;
            while let Some(cmd) = rx.recv().await {
                if cancel_worker.load(Ordering::SeqCst) {
                    break;
                }
                match cmd {
                    PipelineCommand::ReadyAudio {
                        text,
                        audio_base64,
                        media_type,
                        is_filler,
                    } => {
                        if cancel_worker.load(Ordering::SeqCst) {
                            break;
                        }
                        seq += 1;
                        if !is_filler {
                            hub.sessions.publish(
                                &user_owned,
                                &thread_owned,
                                make_state_event(
                                    &thread_owned,
                                    Some(turn_owned.clone()),
                                    "speaking",
                                ),
                            );
                        }
                        hub.sessions.publish(
                            &user_owned,
                            &thread_owned,
                            ThreadVoiceEvent {
                                id: Uuid::new_v4().to_string(),
                                event_type: "speech".to_owned(),
                                thread_id: thread_owned.clone(),
                                turn_id: Some(turn_owned.clone()),
                                seq: Some(seq),
                                state: None,
                                text: Some(text),
                                audio_base64,
                                media_type,
                                blocked: None,
                                message: None,
                                created_at: now(),
                            },
                        );
                    }
                    PipelineCommand::PendingAudio {
                        text,
                        rx: audio_rx,
                        is_filler,
                        filler_bucket,
                    } => {
                        let synthesized = audio_rx.await.ok().flatten();
                        if cancel_worker.load(Ordering::SeqCst) {
                            if is_filler {
                                hub.metrics.record_filler_playback(
                                    "session",
                                    "session_cancelled",
                                    filler_bucket,
                                    Some(&turn_owned),
                                    None,
                                );
                            }
                            break;
                        }
                        let (audio_base64, media_type) = match synthesized {
                            Some((b64, mime)) => (Some(b64), Some(mime)),
                            None => (None, None),
                        };
                        if is_filler {
                            let outcome = if audio_base64.is_some() {
                                "session_sent_sse"
                            } else {
                                "session_tts_failed"
                            };
                            hub.metrics.record_filler_playback(
                                "session",
                                outcome,
                                filler_bucket,
                                Some(&turn_owned),
                                None,
                            );
                        }
                        seq += 1;
                        if !is_filler {
                            hub.sessions.publish(
                                &user_owned,
                                &thread_owned,
                                make_state_event(
                                    &thread_owned,
                                    Some(turn_owned.clone()),
                                    "speaking",
                                ),
                            );
                        }
                        hub.sessions.publish(
                            &user_owned,
                            &thread_owned,
                            ThreadVoiceEvent {
                                id: Uuid::new_v4().to_string(),
                                event_type: "speech".to_owned(),
                                thread_id: thread_owned.clone(),
                                turn_id: Some(turn_owned.clone()),
                                seq: Some(seq),
                                state: None,
                                text: Some(text),
                                audio_base64,
                                media_type,
                                blocked: None,
                                message: None,
                                created_at: now(),
                            },
                        );
                    }
                    PipelineCommand::Finish { done } => {
                        if cancel_worker.load(Ordering::SeqCst) {
                            break;
                        }
                        hub.sessions.publish(&user_owned, &thread_owned, done);
                        hub.sessions.publish(
                            &user_owned,
                            &thread_owned,
                            make_state_event(&thread_owned, Some(turn_owned.clone()), "idle"),
                        );
                        break;
                    }
                }
            }
        });

        session.active_turn = Some(ActiveTurnPipeline {
            turn_id: turn_id.to_owned(),
            cancel: Arc::clone(&cancel),
            tx: tx.clone(),
            streamed_answer: false,
        });
        (tx, cancel)
    }

    fn mark_streamed_answer(&self, user_id: &str, thread_id: &str, turn_id: &str) {
        let key = (user_id.to_owned(), thread_id.to_owned());
        let mut sessions = self.sessions.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(session) = sessions.get_mut(&key)
            && let Some(active) = session.active_turn.as_mut()
            && active.turn_id == turn_id
        {
            active.streamed_answer = true;
        }
    }

    fn take_turn_streamed_answer(&self, user_id: &str, thread_id: &str) -> (Option<String>, bool) {
        let key = (user_id.to_owned(), thread_id.to_owned());
        let sessions = self.sessions.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(session) = sessions.get(&key)
            && let Some(active) = session.active_turn.as_ref()
            && !active.cancel.load(Ordering::SeqCst)
        {
            return (Some(active.turn_id.clone()), active.streamed_answer);
        }
        (None, false)
    }

    fn finish_active_turn(&self, user_id: &str, thread_id: &str, done: ThreadVoiceEvent) -> bool {
        let key = (user_id.to_owned(), thread_id.to_owned());
        let mut sessions = self.sessions.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(session) = sessions.get_mut(&key)
            && let Some(active) = session.active_turn.take()
            && !active.cancel.load(Ordering::SeqCst)
        {
            return active.tx.send(PipelineCommand::Finish { done }).is_ok();
        }
        false
    }
}

fn normalize_voice_language(raw: Option<&str>) -> String {
    match raw {
        Some(value) if value.trim().to_ascii_lowercase().starts_with("en") => "en".to_owned(),
        _ => "zh".to_owned(),
    }
}

fn filler_phrases(language: &str, bucket: &str) -> Option<&'static [&'static str]> {
    let is_en = language.eq_ignore_ascii_case("en");
    match (is_en, bucket) {
        (false, "ack_neutral") => Some(&["嗯，收到。", "明白。"]),
        (false, "check_lookup") => Some(&["好的，我查一下。", "稍等，我看一眼。"]),
        (false, "think_analyze") => Some(&["嗯，我想一下。", "我分析一下。"]),
        (false, "execute_action") => Some(&["好的，我来处理。", "收到，这就办。"]),
        (false, "working") => Some(&["正在处理，稍等一下。", "还在跑，马上就好。"]),
        (true, "ack_neutral") => Some(&["Got it.", "Understood."]),
        (true, "check_lookup") => Some(&["Let me check.", "One sec, looking that up."]),
        (true, "think_analyze") => Some(&["Let me think.", "Let me look into that."]),
        (true, "execute_action") => Some(&["On it.", "Sure, handling that now."]),
        (true, "working") => Some(&["Working on it.", "Almost there."]),
        _ => None,
    }
}

fn warm_filler_phrases(language: &str) -> Vec<&'static str> {
    let mut out = Vec::new();
    for bucket in [
        "ack_neutral",
        "check_lookup",
        "think_analyze",
        "execute_action",
        "working",
    ] {
        if let Some(phrases) = filler_phrases(language, bucket)
            && let Some(first) = phrases.first()
        {
            out.push(*first);
        }
    }
    out
}

fn filler_cache_key(
    user_id: &str,
    tts_model: &str,
    tts_voice: &str,
    language: &str,
    phrase: &str,
) -> String {
    format!(
        "{}::{}::{}::{}::{}",
        user_id,
        tts_model.trim(),
        tts_voice.trim(),
        language,
        phrase
    )
}

fn make_state_event(thread_id: &str, turn_id: Option<String>, state: &str) -> ThreadVoiceEvent {
    ThreadVoiceEvent {
        id: Uuid::new_v4().to_string(),
        event_type: "state".to_owned(),
        thread_id: thread_id.to_owned(),
        turn_id,
        seq: None,
        state: Some(state.to_owned()),
        text: None,
        audio_base64: None,
        media_type: None,
        blocked: None,
        message: None,
        created_at: now(),
    }
}

async fn synthesize_speech_base64(
    state: &AppState,
    upstream: &Upstream,
    tts_model: &str,
    tts_voice: &str,
    text: &str,
) -> Option<(String, String)> {
    let cleaned = text.trim();
    if cleaned.is_empty() || tts_model.trim().is_empty() || tts_voice.trim().is_empty() {
        return None;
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
            "model": tts_model.trim(),
            "input": cleaned,
            "voice": tts_voice.trim(),
        }))
        .timeout(Duration::from_secs(30))
        .send()
        .await
        .ok()?;
    if !response.status().is_success() {
        return None;
    }
    let media_type = response
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("audio/wav")
        .split(';')
        .next()
        .unwrap_or("audio/wav")
        .trim()
        .to_owned();
    let bytes = response.bytes().await.ok()?;
    if bytes.is_empty() {
        return None;
    }
    Some((
        base64::engine::general_purpose::STANDARD.encode(bytes),
        media_type,
    ))
}

async fn load_tts_profile(state: &AppState, user: &User) -> Option<(Upstream, String, String)> {
    let (settings, upstream) = user_db(state, user, false, |connection| {
        Ok((
            voice::build_settings_view(connection)?,
            upstreams::account(connection)?,
        ))
    })
    .await
    .ok()?;
    let upstream = upstream?;
    if settings.tts_model.trim().is_empty() || settings.tts_voice.trim().is_empty() {
        return None;
    }
    Some((upstream, settings.tts_model, settings.tts_voice))
}

fn spawn_sentence_synthesis(
    state: AppState,
    user: User,
    tx: &mpsc::UnboundedSender<PipelineCommand>,
    cancel: Arc<AtomicBool>,
    sentence: String,
    is_filler: bool,
) {
    let (oneshot_tx, oneshot_rx) = oneshot::channel();
    if tx
        .send(PipelineCommand::PendingAudio {
            text: sentence.clone(),
            rx: oneshot_rx,
            is_filler,
            filler_bucket: "none",
        })
        .is_err()
    {
        return;
    }
    tokio::spawn(async move {
        if cancel.load(Ordering::SeqCst) {
            return;
        }
        let result =
            if let Some((upstream, tts_model, tts_voice)) = load_tts_profile(&state, &user).await {
                if cancel.load(Ordering::SeqCst) {
                    return;
                }
                synthesize_speech_base64(&state, &upstream, &tts_model, &tts_voice, &sentence).await
            } else {
                None
            };
        if !cancel.load(Ordering::SeqCst) {
            let _ = oneshot_tx.send(result);
        }
    });
}

fn enqueue_filler_for_turn(
    state: &AppState,
    user: &User,
    thread_id: &str,
    tx: &mpsc::UnboundedSender<PipelineCommand>,
    cancel: Arc<AtomicBool>,
    bucket: &'static str,
) {
    let Some(phrase) = state
        .voice
        .sessions
        .next_filler_phrase(&user.id, thread_id, bucket)
    else {
        return;
    };
    let language = state.voice.sessions.language_for(&user.id, thread_id);
    let state_clone = state.clone();
    let user_clone = user.clone();
    let phrase_owned = phrase.to_owned();
    let (oneshot_tx, oneshot_rx) = oneshot::channel();
    if tx
        .send(PipelineCommand::PendingAudio {
            text: phrase_owned.clone(),
            rx: oneshot_rx,
            is_filler: true,
            filler_bucket: bucket,
        })
        .is_err()
    {
        return;
    }
    tokio::spawn(async move {
        if cancel.load(Ordering::SeqCst) {
            return;
        }
        let Some((upstream, tts_model, tts_voice)) =
            load_tts_profile(&state_clone, &user_clone).await
        else {
            let _ = oneshot_tx.send(None);
            return;
        };
        let cache_key = filler_cache_key(
            &user_clone.id,
            &tts_model,
            &tts_voice,
            &language,
            &phrase_owned,
        );
        if let Some(hit) = state_clone.voice.sessions.get_cached_filler(&cache_key) {
            let _ = oneshot_tx.send(Some((hit.audio_base64, hit.media_type)));
            return;
        }
        if cancel.load(Ordering::SeqCst) {
            return;
        }
        let synthesized = synthesize_speech_base64(
            &state_clone,
            &upstream,
            &tts_model,
            &tts_voice,
            &phrase_owned,
        )
        .await;
        if let Some((ref b64, ref mime)) = synthesized {
            state_clone.voice.sessions.put_cached_filler(
                cache_key,
                CachedAudio {
                    audio_base64: b64.clone(),
                    media_type: mime.clone(),
                },
            );
        }
        if !cancel.load(Ordering::SeqCst) {
            let _ = oneshot_tx.send(synthesized);
        }
    });
}

fn spawn_filler_warmup(state: AppState, user: User, language: String, cancel: Arc<AtomicBool>) {
    tokio::spawn(async move {
        let Some((upstream, tts_model, tts_voice)) = load_tts_profile(&state, &user).await else {
            return;
        };
        for phrase in warm_filler_phrases(&language) {
            if cancel.load(Ordering::SeqCst) {
                break;
            }
            let key = filler_cache_key(&user.id, &tts_model, &tts_voice, &language, phrase);
            if state.voice.sessions.get_cached_filler(&key).is_some() {
                continue;
            }
            if let Some((b64, mime)) =
                synthesize_speech_base64(&state, &upstream, &tts_model, &tts_voice, phrase).await
            {
                state.voice.sessions.put_cached_filler(
                    key,
                    CachedAudio {
                        audio_base64: b64,
                        media_type: mime,
                    },
                );
            }
        }
    });
}

async fn verify_live_thread(
    state: &AppState,
    user: &User,
    thread_id: &str,
) -> Result<ThreadView, ApiError> {
    let thread = read_thread_for(state, user, thread_id.to_owned()).await?;
    if thread.archived_at.is_some() {
        return Err(ApiError::not_found("thread not found"));
    }
    Ok(thread)
}

pub(super) async fn thread_events(
    State(state): State<AppState>,
    axum::Extension(identity): axum::Extension<Caller>,
    AxumPath(thread_id): AxumPath<String>,
    Query(query): Query<ThreadEventsQuery>,
) -> Result<Sse<impl futures_util::Stream<Item = Result<Event, Infallible>>>, ApiError> {
    let _thread = verify_live_thread(&state, &identity.user, &thread_id).await?;
    let language = normalize_voice_language(query.language.as_deref());
    let settings = user_db(&state, &identity.user, true, |connection| {
        voice::build_settings_view(connection)
    })
    .await?;

    let (mut rx, guard) = state
        .voice
        .sessions
        .subscribe(&identity.user.id, &thread_id, &language);
    let warm_cancel = Arc::new(AtomicBool::new(false));
    if settings.ready {
        spawn_filler_warmup(
            state.clone(),
            identity.user.clone(),
            language,
            Arc::clone(&warm_cancel),
        );
    }

    let hub = state.voice.clone();
    let ready_flag = settings.ready;
    let thread_id_ready = thread_id.clone();

    let stream = async_stream::stream! {
        struct LiveThreadGuard {
            hub: Arc<voice::DeskHub>,
            guard: ThreadSubscriptionGuard,
            warm_cancel: Arc<AtomicBool>,
        }
        impl Drop for LiveThreadGuard {
            fn drop(&mut self) {
                self.warm_cancel.store(true, Ordering::SeqCst);
                self.hub.sessions.unsubscribe(
                    &self.guard.user_id,
                    &self.guard.thread_id,
                    self.guard.subscriber_id,
                );
            }
        }
        let _live = LiveThreadGuard { hub, guard, warm_cancel };

        let ready_payload = json!({
            "connected": true,
            "thread_id": thread_id_ready,
            "ready": ready_flag,
            "ts": now(),
        })
        .to_string();
        yield Ok(Event::default().event("ready").data(ready_payload));

        while let Some(event) = rx.recv().await {
            if let Ok(data) = serde_json::to_string(&event) {
                yield Ok(Event::default().event(event.event_type.clone()).data(data));
            }
        }
    };
    Ok(Sse::new(stream).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(15))
            .text("keepalive"),
    ))
}

pub(super) async fn thread_utterance(
    State(state): State<AppState>,
    axum::Extension(identity): axum::Extension<Caller>,
    AxumPath(thread_id): AxumPath<String>,
    mut multipart: Multipart,
) -> Result<Json<ThreadUtteranceView>, ApiError> {
    let thread = verify_live_thread(&state, &identity.user, &thread_id).await?;

    let mut audio_bytes: Option<Vec<u8>> = None;
    let mut audio_media_type = "audio/webm".to_owned();
    let mut text_input: Option<String> = None;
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
                if bytes.len() > 24 * 1024 * 1024 {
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

    let normalized_lang = normalize_voice_language(language.as_deref());
    state
        .voice
        .sessions
        .set_language(&identity.user.id, &thread.id, &normalized_lang);

    let (settings, upstream) = user_db(&state, &identity.user, true, |connection| {
        Ok((
            voice::build_settings_view(connection)?,
            upstreams::account(connection)?,
        ))
    })
    .await?;
    let upstream = upstream.ok_or_else(|| {
        ApiError::conflict("no inference endpoint configured: paste a Norm consumer key in Personal settings first")
    })?;

    let effective_stt = thread
        .audio_transcription_model
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(settings.effective_stt_model.as_str())
        .to_owned();

    let utterance_started_at = Instant::now();
    let filler_model = settings.filler_decision_model.trim().to_owned();
    let mut parallel_filler_task: Option<tokio::task::JoinHandle<voice::FillerDecisionRun>> = None;
    let mut stt_ms: Option<u64> = None;

    let (transcript, audio_ref, media_type) = if let Some(bytes) = audio_bytes {
        if effective_stt.is_empty() {
            return Err(ApiError::conflict(
                "speech-to-text model must be configured in the voice Thread preset first",
            ));
        }
        let audio_byte_len = bytes.len();
        let reference = objects::put(&state.data_dir, &bytes)?;

        if !was_interrupting
            && !filler_model.is_empty()
            && voice::decision_model_supports_audio(&filler_model)
        {
            let decision_state = voice::build_audio_decision_state(&bytes, &audio_media_type);
            let state_clone = state.clone();
            let upstream_clone = upstream.clone();
            let model_clone = filler_model.clone();
            parallel_filler_task = Some(tokio::spawn(async move {
                voice::decide_voice_filler_measured(
                    &state_clone,
                    &upstream_clone,
                    &model_clone,
                    decision_state,
                    Duration::from_secs(8),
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
            &effective_stt,
            language.as_deref(),
            None,
        )
        .await
        {
            Ok(pair) => {
                let elapsed = stt_started.elapsed().as_millis() as u64;
                stt_ms = Some(elapsed);
                state.voice.metrics.record_stt(
                    "session",
                    "ok",
                    "solo",
                    &effective_stt,
                    audio_byte_len,
                    elapsed,
                    pair.0.chars().count(),
                );
                pair
            }
            Err(err) if voice::is_no_speech_asr_error(&err.message) => {
                let elapsed = stt_started.elapsed().as_millis() as u64;
                state.voice.metrics.record_stt(
                    "session",
                    "no_speech",
                    "solo",
                    &effective_stt,
                    audio_byte_len,
                    elapsed,
                    0,
                );
                voice::abort_parallel_filler_task(
                    &state.voice.metrics,
                    parallel_filler_task.take(),
                    "session",
                    &filler_model,
                );
                return Ok(Json(ThreadUtteranceView {
                    accepted: false,
                    resumed_playback: was_interrupting,
                    ignored: !was_interrupting,
                    transcript: String::new(),
                    thread_id: thread.id,
                    turn_id: None,
                }));
            }
            Err(err) => {
                let elapsed = stt_started.elapsed().as_millis() as u64;
                state.voice.metrics.record_stt(
                    "session",
                    "error",
                    "solo",
                    &effective_stt,
                    audio_byte_len,
                    elapsed,
                    0,
                );
                voice::abort_parallel_filler_task(
                    &state.voice.metrics,
                    parallel_filler_task.take(),
                    "session",
                    &filler_model,
                );
                return Err(err);
            }
        };
        let stt_model = effective_stt.clone();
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

    if voice::is_empty_or_asr_hallucination(&transcript) {
        voice::abort_parallel_filler_task(
            &state.voice.metrics,
            parallel_filler_task.take(),
            "session",
            &filler_model,
        );
        return Ok(Json(ThreadUtteranceView {
            accepted: false,
            resumed_playback: was_interrupting,
            ignored: !was_interrupting,
            transcript,
            thread_id: thread.id,
            turn_id: None,
        }));
    }

    if was_interrupting && voice::is_backchannel_continuation(&transcript) {
        voice::abort_parallel_filler_task(
            &state.voice.metrics,
            parallel_filler_task.take(),
            "session",
            &filler_model,
        );
        return Ok(Json(ThreadUtteranceView {
            accepted: false,
            resumed_playback: true,
            ignored: false,
            transcript,
            thread_id: thread.id,
            turn_id: None,
        }));
    }

    if was_interrupting && (interrupted_spoken.is_some() || interrupted_unspoken.is_some()) {
        let spoken = interrupted_spoken.as_deref().unwrap_or("");
        let unspoken = interrupted_unspoken.as_deref().unwrap_or("");
        let note = if normalized_lang == "en" {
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
        let tid = thread.id.clone();
        let _ = user_db(&state, &identity.user, false, move |connection| {
            let payload = json!({ "type": "context", "content": truncate_chars(&note, 2000) });
            persist_history_record(
                connection,
                HistoryRecordInsert {
                    thread_id: &tid,
                    kind: "activity",
                    payload: &payload,
                    created_at: now(),
                },
            )?;
            Ok(())
        })
        .await;
    }

    state
        .voice
        .sessions
        .cancel_active_turn(&identity.user.id, &thread.id);

    let payload =
        voice::build_voice_input_payload(&transcript, audio_ref.as_deref(), media_type.as_deref())?;

    let enqueued_at = Instant::now();
    let (req_res, filler_bucket) = if let Some(handle) = parallel_filler_task.take() {
        let req_res = enqueue_request(
            state.clone(),
            identity.user.clone(),
            thread.id.clone(),
            payload,
        )
        .await;
        let run = voice::collect_parallel_filler_run(handle).await;
        voice::record_filler_run(
            &state.voice.metrics,
            "session",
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
                thread.id.clone(),
                payload,
            ),
            voice::decide_voice_filler_measured(
                &state,
                &upstream,
                &filler_model,
                json!(transcript),
                Duration::from_millis(1500),
            )
        );
        voice::record_filler_run(
            &state.voice.metrics,
            "session",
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
                surface: "session",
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
            thread.id.clone(),
            payload,
        )
        .await;
        (req_res, "none")
    };
    let req = req_res?;
    let turn_id = req.record_idx.to_string();
    state.voice.metrics.record_turn_enqueued(
        &identity.user.id,
        &thread.id,
        req.record_idx,
        "session",
        utterance_started_at,
        enqueued_at,
        stt_ms,
        filler_bucket,
    );

    if state
        .voice
        .sessions
        .has_subscribers(&identity.user.id, &thread.id)
    {
        let (tx, cancel) = state.voice.sessions.start_or_get_turn(
            Arc::clone(&state.voice),
            &identity.user.id,
            &thread.id,
            &turn_id,
            true,
        );
        state.voice.sessions.publish(
            &identity.user.id,
            &thread.id,
            make_state_event(&thread.id, Some(turn_id.clone()), "thinking"),
        );
        if filler_bucket != "none" {
            enqueue_filler_for_turn(
                &state,
                &identity.user,
                &thread.id,
                &tx,
                cancel,
                filler_bucket,
            );
        } else {
            state.voice.metrics.record_filler_playback(
                "session",
                "decision_none",
                "none",
                Some(&turn_id),
                None,
            );
        }
    }

    Ok(Json(ThreadUtteranceView {
        accepted: true,
        resumed_playback: false,
        ignored: false,
        transcript,
        thread_id: thread.id,
        turn_id: Some(turn_id),
    }))
}

pub(super) async fn thread_interrupt(
    State(state): State<AppState>,
    axum::Extension(identity): axum::Extension<Caller>,
    AxumPath(thread_id): AxumPath<String>,
) -> Result<Json<ThreadInterruptView>, ApiError> {
    let thread = verify_live_thread(&state, &identity.user, &thread_id).await?;
    let pipeline_cancelled = state
        .voice
        .sessions
        .cancel_active_turn(&identity.user.id, &thread.id);
    let inference_cancelled =
        match thread_controls::cancel_for(&state, &identity.user, thread.id.clone()).await {
            Ok(_) => true,
            Err(error)
                if error.status == StatusCode::CONFLICT
                    || error.status == StatusCode::NOT_FOUND =>
            {
                false
            }
            Err(error) => return Err(error),
        };
    if state
        .voice
        .sessions
        .has_subscribers(&identity.user.id, &thread.id)
    {
        state.voice.sessions.publish(
            &identity.user.id,
            &thread.id,
            make_state_event(&thread.id, None, "idle"),
        );
    }
    Ok(Json(ThreadInterruptView {
        ok: true,
        cancelled: pipeline_cancelled || inference_cancelled,
        thread_id: thread.id,
    }))
}

pub(super) fn push_stream_sentence(
    state: &AppState,
    user: &User,
    thread_id: &str,
    turn_id: &str,
    sentence: String,
) {
    if !state.voice.sessions.has_subscribers(&user.id, thread_id) {
        return;
    }
    let (tx, cancel) = state.voice.sessions.start_or_get_turn(
        Arc::clone(&state.voice),
        &user.id,
        thread_id,
        turn_id,
        false,
    );
    state
        .voice
        .sessions
        .mark_streamed_answer(&user.id, thread_id, turn_id);
    spawn_sentence_synthesis(state.clone(), user.clone(), &tx, cancel, sentence, false);
}

pub(super) fn push_tool_working(state: &AppState, user: &User, thread_id: &str, turn_id: &str) {
    if !state.voice.sessions.has_subscribers(&user.id, thread_id) {
        return;
    }
    let (tx, cancel) = state.voice.sessions.start_or_get_turn(
        Arc::clone(&state.voice),
        &user.id,
        thread_id,
        turn_id,
        false,
    );
    state.voice.sessions.publish(
        &user.id,
        thread_id,
        make_state_event(thread_id, Some(turn_id.to_owned()), "working"),
    );
    if state
        .voice
        .sessions
        .allow_working_filler(&user.id, thread_id)
    {
        enqueue_filler_for_turn(state, user, thread_id, &tx, cancel, "working");
    }
}

pub(super) fn on_thread_settled(state: &AppState, user: &User, thread: &ThreadView, output: &str) {
    if !state.voice.sessions.has_subscribers(&user.id, &thread.id) {
        return;
    }
    let (active_turn_id, streamed_answer) = state
        .voice
        .sessions
        .take_turn_streamed_answer(&user.id, &thread.id);
    let cleaned = voice::strip_markdown_for_speech(output);
    let turn_id = active_turn_id.unwrap_or_else(|| "0".to_owned());

    if !streamed_answer && !cleaned.is_empty() {
        let (tx, cancel) = state.voice.sessions.start_or_get_turn(
            Arc::clone(&state.voice),
            &user.id,
            &thread.id,
            &turn_id,
            false,
        );
        for sentence in voice::split_sentences(&cleaned) {
            spawn_sentence_synthesis(
                state.clone(),
                user.clone(),
                &tx,
                Arc::clone(&cancel),
                sentence,
                false,
            );
        }
    }

    let done = ThreadVoiceEvent {
        id: Uuid::new_v4().to_string(),
        event_type: "done".to_owned(),
        thread_id: thread.id.clone(),
        turn_id: Some(turn_id.clone()),
        seq: None,
        state: None,
        text: Some(truncate_chars(&cleaned, 2000)),
        audio_base64: None,
        media_type: None,
        blocked: Some(thread.display_status == "blocked"),
        message: None,
        created_at: now(),
    };

    if !state
        .voice
        .sessions
        .finish_active_turn(&user.id, &thread.id, done.clone())
    {
        state.voice.sessions.publish(&user.id, &thread.id, done);
        state.voice.sessions.publish(
            &user.id,
            &thread.id,
            make_state_event(&thread.id, Some(turn_id), "idle"),
        );
    }
}

pub(super) fn on_thread_failed(
    state: &AppState,
    user: &User,
    thread: &ThreadView,
    error_message: &str,
) {
    if !state.voice.sessions.has_subscribers(&user.id, &thread.id) {
        return;
    }
    let (active_turn_id, streamed_answer) = state
        .voice
        .sessions
        .take_turn_streamed_answer(&user.id, &thread.id);
    let turn_id = active_turn_id.unwrap_or_else(|| "0".to_owned());
    let summary = truncate_chars(&voice::strip_markdown_for_speech(error_message), 200);
    let lang = state.voice.sessions.language_for(&user.id, &thread.id);
    let spoken = if lang == "en" {
        format!("Something went wrong: {summary}")
    } else {
        format!("处理遇到问题：{summary}")
    };

    if !streamed_answer {
        let (tx, _cancel) = state.voice.sessions.start_or_get_turn(
            Arc::clone(&state.voice),
            &user.id,
            &thread.id,
            &turn_id,
            false,
        );
        let _ = tx.send(PipelineCommand::ReadyAudio {
            text: spoken,
            audio_base64: None,
            media_type: None,
            is_filler: false,
        });
    }

    let err_event = ThreadVoiceEvent {
        id: Uuid::new_v4().to_string(),
        event_type: "error".to_owned(),
        thread_id: thread.id.clone(),
        turn_id: Some(turn_id.clone()),
        seq: None,
        state: None,
        text: None,
        audio_base64: None,
        media_type: None,
        blocked: None,
        message: Some(summary),
        created_at: now(),
    };
    if !state
        .voice
        .sessions
        .finish_active_turn(&user.id, &thread.id, err_event.clone())
    {
        state
            .voice
            .sessions
            .publish(&user.id, &thread.id, err_event);
        state.voice.sessions.publish(
            &user.id,
            &thread.id,
            make_state_event(&thread.id, Some(turn_id), "idle"),
        );
    }
}
