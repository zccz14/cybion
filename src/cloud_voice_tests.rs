use super::*;
use crate::cloud::tests::{insert_upstream_with_key, test_state};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

fn identity(user: &User) -> axum::Extension<Caller> {
    axum::Extension(Caller {
        user: user.clone(),
        credential: Credential::Session {
            bearer: String::new(),
        },
    })
}

#[test]
fn voice_sentence_splitter_handles_chinese_english_and_merges_short_fragments() {
    let zh = voice::split_sentences(
        "主线程构建已经全部完成，共修改了三个核心文件。现在需要你确认是否直接发布到生产环境吗？",
    );
    assert_eq!(zh.len(), 2);
    assert!(zh[0].contains("三个核心文件"));
    assert!(zh[1].contains("生产环境"));

    let merged = voice::split_sentences("好了！收到。");
    assert_eq!(merged.len(), 1);

    let en = voice::split_sentences(
        "Build passed on Linux US. Two integration suites ran cleanly! Ready?",
    );
    assert_eq!(en.len(), 2);
    assert!(en[0].contains("Build passed"));
    assert!(en[1].contains("Ready?"));

    assert!(voice::split_sentences("   \n  ").is_empty());
}

#[test]
fn voice_markdown_stripper_removes_code_blocks_and_formatting() {
    let raw = "## Summary\n- **Passed**: `42` tests\n```rust\nfn main() {}\n```\nDone.";
    let stripped = voice::strip_markdown_for_speech(raw);
    assert!(!stripped.contains("fn main"));
    assert!(!stripped.contains("**"));
    assert!(stripped.contains("Summary"));
    assert!(stripped.contains("Passed: 42 tests"));
    assert!(stripped.contains("Done."));
}

#[test]
fn voice_wake_word_matching_is_case_insensitive() {
    let words = vec!["Cybion".to_owned(), "赛比翁".to_owned()];
    assert!(voice::matches_wake_word(
        "hey cybion check the build",
        &words
    ));
    assert!(voice::matches_wake_word("赛比翁帮我看一下线程", &words));
    assert!(!voice::matches_wake_word("中午我们去吃拉面吧", &words));
}

#[tokio::test]
async fn voice_settings_crud_and_readiness_work() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "voice-settings-user").unwrap();

    let initial = voice::read_settings(State(state.clone()), identity(&user))
        .await
        .unwrap()
        .0;
    assert!(!initial.ready);
    assert_eq!(initial.presence_mode, "solo");
    assert_eq!(initial.router_reasoning_effort, "none");

    insert_upstream_with_key(&state, &user, "norm", "http://127.0.0.1:9/v1", "sk-norm").await;

    // Configure model, reasoning effort, and STT via the built-in `voice` Thread preset.
    let mut voice_preset = read_thread_preset(
        State(state.clone()),
        identity(&user),
        AxumPath(VOICE_PRESET_NAME.to_owned()),
    )
    .await
    .unwrap()
    .0
    .settings;
    voice_preset.model = "gpt-5-mini".to_owned();
    voice_preset.reasoning_effort = "low".to_owned();
    voice_preset.audio_transcription_model = Some("whisper-1".to_owned());
    let _ = update_thread_preset(
        State(state.clone()),
        identity(&user),
        AxumPath(VOICE_PRESET_NAME.to_owned()),
        Json(ThreadPresetInput {
            name: None,
            use_when: VOICE_PRESET_USE_WHEN.to_owned(),
            settings: voice_preset,
        }),
    )
    .await
    .unwrap();

    let updated = voice::update_settings(
        State(state.clone()),
        identity(&user),
        Json(voice::UpdateVoiceSettingsInput {
            tts_model: Some("qwen3-tts-flash".to_owned()),
            tts_voice: Some("Cherry".to_owned()),
            presence_mode: Some("shared".to_owned()),
            wake_words: Some(vec!["Cybion".to_owned(), "总控".to_owned()]),
            filler_decision_model: Some("jev-1.14".to_owned()),
        }),
    )
    .await
    .unwrap()
    .0;
    assert!(updated.ready);
    assert_eq!(updated.effective_stt_model, "whisper-1");
    assert_eq!(updated.tts_model, "qwen3-tts-flash");
    assert_eq!(updated.tts_voice, "Cherry");
    assert_eq!(updated.effective_router_model, "gpt-5-mini");
    assert_eq!(updated.router_reasoning_effort, "low");
    assert_eq!(updated.presence_mode, "shared");
    assert_eq!(updated.wake_words, vec!["Cybion", "总控"]);
    assert_eq!(updated.filler_decision_model, "jev-1.14");
}

#[tokio::test]
async fn voice_hub_respects_zero_cost_when_no_subscribers_and_delivers_when_subscribed() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "voice-hub-user").unwrap();
    assert!(!state.voice.has_subscribers(&user.id));

    let (mut rx, guard) = state.voice.subscribe(&user.id);
    assert!(state.voice.has_subscribers(&user.id));

    voice::on_machine_alert(&state, &user, Some("t-um"), "disk usage exceeded 90%").await;
    let event = rx.recv().await.unwrap();
    assert_eq!(event.event_type, "alert");
    assert_eq!(event.priority, "P1");
    assert!(event.summary.contains("disk usage") || !event.sentences.is_empty());

    drop(rx);
    drop(guard);
    assert!(!state.voice.has_subscribers(&user.id));
}

#[tokio::test]
async fn voice_voices_and_speak_proxy_to_account_upstream() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "voice-proxy-user").unwrap();

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = tokio::spawn(async move {
        // Request 1: GET /v1/audio/voices?model=qwen3-tts-flash
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buf = [0_u8; 4096];
        let n = socket.read(&mut buf).await.unwrap();
        let head = String::from_utf8_lossy(&buf[..n]);
        assert!(head.starts_with("GET /v1/audio/voices?model=qwen3-tts-flash "));
        let body = json!({
            "object": "list",
            "data": [{"id": "Cherry", "name": "Cherry", "note": "warm"}]
        })
        .to_string();
        socket
            .write_all(
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .as_bytes(),
            )
            .await
            .unwrap();

        // Request 2: POST /v1/audio/speech
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut buf = [0_u8; 4096];
        let n = socket.read(&mut buf).await.unwrap();
        let req = String::from_utf8_lossy(&buf[..n]);
        assert!(req.starts_with("POST /v1/audio/speech "));
        assert!(req.contains("Cherry"));
        let wav = b"RIFFdemoWAVE";
        socket
            .write_all(
                format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: audio/wav\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    wav.len()
                )
                .as_bytes(),
            )
            .await
            .unwrap();
        socket.write_all(wav).await.unwrap();
    });

    insert_upstream_with_key(
        &state,
        &user,
        "norm",
        &format!("http://127.0.0.1:{port}/v1"),
        "sk-voice",
    )
    .await;

    let voices = voice::list_voices(
        State(state.clone()),
        identity(&user),
        Query(voice::VoicesQuery {
            model: "qwen3-tts-flash".to_owned(),
        }),
    )
    .await
    .unwrap()
    .0;
    assert_eq!(voices.voices.len(), 1);
    assert_eq!(voices.voices[0].id, "Cherry");

    let speech = voice::speak(
        State(state.clone()),
        identity(&user),
        Json(voice::SpeakInput {
            text: "你好，总控台就绪。".to_owned(),
            model: Some("qwen3-tts-flash".to_owned()),
            voice: Some("Cherry".to_owned()),
        }),
    )
    .await
    .unwrap();
    assert_eq!(speech.status(), StatusCode::OK);
    assert_eq!(
        speech
            .headers()
            .get(header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok()),
        Some("audio/wav")
    );
    server.await.unwrap();
}

#[tokio::test]
async fn voice_settings_reject_invalid_reasoning_effort_and_forward_effort_to_responses() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "voice-effort-user").unwrap();

    let mut invalid_preset = read_thread_preset(
        State(state.clone()),
        identity(&user),
        AxumPath(VOICE_PRESET_NAME.to_owned()),
    )
    .await
    .unwrap()
    .0
    .settings;
    invalid_preset.reasoning_effort = "ultra".to_owned();
    let invalid = update_thread_preset(
        State(state.clone()),
        identity(&user),
        AxumPath(VOICE_PRESET_NAME.to_owned()),
        Json(ThreadPresetInput {
            name: None,
            use_when: VOICE_PRESET_USE_WHEN.to_owned(),
            settings: invalid_preset,
        }),
    )
    .await;
    assert!(invalid.is_err());

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let server = tokio::spawn(async move {
        let mut captured = Vec::new();
        for _ in 0..2 {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut raw = Vec::new();
            let mut chunk = [0_u8; 4096];
            loop {
                let n = socket.read(&mut chunk).await.unwrap();
                if n == 0 {
                    break;
                }
                raw.extend_from_slice(&chunk[..n]);
                let text = String::from_utf8_lossy(&raw);
                if let Some(idx) = text.find("\r\n\r\n") {
                    let head = &text[..idx];
                    let content_len = head
                        .lines()
                        .find_map(|line| {
                            let (k, v) = line.split_once(':')?;
                            k.eq_ignore_ascii_case("content-length")
                                .then(|| v.trim().parse::<usize>().ok())
                                .flatten()
                        })
                        .unwrap_or(0);
                    if raw.len() >= idx + 4 + content_len {
                        let body_slice = &raw[idx + 4..idx + 4 + content_len];
                        captured.push(serde_json::from_slice::<Value>(body_slice).unwrap());
                        break;
                    }
                }
            }
            let body = json!({
                "output": [{
                    "type": "message",
                    "role": "assistant",
                    "content": [{ "type": "output_text", "text": "简报完成。" }]
                }]
            })
            .to_string();
            socket
                .write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                    .as_bytes(),
                )
                .await
                .unwrap();
        }
        captured
    });

    insert_upstream_with_key(
        &state,
        &user,
        "norm",
        &format!("http://127.0.0.1:{port}/v1"),
        "sk-effort",
    )
    .await;

    let (mut rx, _guard) = state.voice.subscribe(&user.id);
    // Default effort is "none"
    voice::on_machine_alert(&state, &user, Some("t-effort-1"), "check disk").await;
    let first = rx.recv().await.unwrap();
    assert_eq!(first.summary, "简报完成。");

    // Update effort to "low" via the built-in `voice` preset
    let mut low_preset = read_thread_preset(
        State(state.clone()),
        identity(&user),
        AxumPath(VOICE_PRESET_NAME.to_owned()),
    )
    .await
    .unwrap()
    .0
    .settings;
    low_preset.reasoning_effort = "low".to_owned();
    let _ = update_thread_preset(
        State(state.clone()),
        identity(&user),
        AxumPath(VOICE_PRESET_NAME.to_owned()),
        Json(ThreadPresetInput {
            name: None,
            use_when: VOICE_PRESET_USE_WHEN.to_owned(),
            settings: low_preset,
        }),
    )
    .await
    .unwrap();
    voice::on_machine_alert(&state, &user, Some("t-effort-2"), "check cpu").await;
    let second = rx.recv().await.unwrap();
    assert_eq!(second.summary, "简报完成。");

    let captured = server.await.unwrap();
    assert_eq!(captured[0]["reasoning"]["effort"], json!("none"));
    assert_eq!(captured[1]["reasoning"]["effort"], json!("low"));
}

#[tokio::test]
async fn voice_stream_emitter_splits_live_sentences_skips_code_blocks_and_reports_tools() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "voice-stream-user").unwrap();
    state.voice.set_master_thread(&user.id, "master-1");
    let (mut rx, _guard) = state.voice.subscribe(&user.id);

    let mut emitter =
        voice::StreamEmitter::maybe_new(&state, &user, "master-1", "语音总控", Some(42))
            .expect("subscribed master thread must create stream emitter");

    // Non-master thread gets no emitter
    assert!(
        voice::StreamEmitter::maybe_new(&state, &user, "other-thread", "Other", Some(43)).is_none()
    );

    emitter.on_event(&crate::responses::ResponseEvent::OutputTextDelta {
        delta: "版本 v0.9.18 已经构建完成。接下来".to_owned(),
        item_id: None,
        content_index: None,
    });
    let first = rx.recv().await.unwrap();
    assert_eq!(first.event_type, "master_sentence");
    assert_eq!(first.turn_id.as_deref(), Some("42"));
    assert_eq!(first.sentences, vec!["版本 v0.9.18 已经构建完成。"]);

    // Code block content is ignored while trailing prose is flushed
    emitter.on_event(&crate::responses::ResponseEvent::OutputTextDelta {
        delta: "看代码\n```rust\nfn secret() {}\n```\n测试全过了！".to_owned(),
        item_id: None,
        content_index: None,
    });
    let second = rx.recv().await.unwrap();
    assert_eq!(second.event_type, "master_sentence");
    assert_eq!(second.sentences, vec!["接下来看代码"]);
    let third = rx.recv().await.unwrap();
    assert_eq!(third.event_type, "master_sentence");
    assert_eq!(third.sentences, vec!["测试全过了！"]);

    // Tool call emits master_status
    emitter.on_event(&crate::responses::ResponseEvent::OutputItemAdded(
        crate::responses::ResponseItem::FunctionCall(crate::responses::FunctionCall {
            id: None,
            name: "create_thread".to_owned(),
            call_id: "call-1".to_owned(),
            arguments: "{}".to_owned(),
            namespace: None,
            encrypted_function_args: None,
            extra: Default::default(),
        }),
    ));
    let status = rx.recv().await.unwrap();
    assert_eq!(status.event_type, "master_status");
    assert_eq!(status.summary, "tool:create_thread");

    // Trailing fragment flushed on completion
    emitter.on_event(&crate::responses::ResponseEvent::OutputTextDelta {
        delta: "已派发子线程处理".to_owned(),
        item_id: None,
        content_index: None,
    });
    emitter.flush();
    let tail = rx.recv().await.unwrap();
    assert_eq!(tail.event_type, "master_sentence");
    assert_eq!(tail.sentences, vec!["已派发子线程处理"]);
}

#[tokio::test]
async fn voice_master_thread_lifecycle_reset_and_briefing_context_memory() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "voice-master-lifecycle").unwrap();
    insert_upstream_with_key(&state, &user, "norm", "http://127.0.0.1:9/v1", "sk-test").await;

    // 1. Reset creates a brand-new persistent master thread and persists master_thread_id
    let first = voice::reset_master_thread(
        State(state.clone()),
        identity(&user),
        Some(Json(voice::ResetMasterThreadInput {
            language: Some("zh".to_owned()),
        })),
    )
    .await
    .unwrap()
    .0;
    assert_eq!(first.master_thread.title, "语音总控");
    assert_eq!(
        first.settings.master_thread_id.as_deref(),
        Some(first.master_thread.id.as_str())
    );

    // desk_state returns the master thread summary
    let desk = voice::desk_state(State(state.clone()), identity(&user))
        .await
        .unwrap()
        .0;
    assert_eq!(
        desk.master_thread.as_ref().map(|t| t.id.as_str()),
        Some(first.master_thread.id.as_str())
    );

    // 2. Updating the built-in `voice` preset immediately syncs onto the live master thread
    let mut synced_preset = read_thread_preset(
        State(state.clone()),
        identity(&user),
        AxumPath(VOICE_PRESET_NAME.to_owned()),
    )
    .await
    .unwrap()
    .0
    .settings;
    synced_preset.model = "deepseek-flash".to_owned();
    synced_preset.reasoning_effort = "low".to_owned();
    synced_preset.audio_transcription_model = Some("qwen-asr".to_owned());
    let _ = update_thread_preset(
        State(state.clone()),
        identity(&user),
        AxumPath(VOICE_PRESET_NAME.to_owned()),
        Json(ThreadPresetInput {
            name: None,
            use_when: VOICE_PRESET_USE_WHEN.to_owned(),
            settings: synced_preset,
        }),
    )
    .await
    .unwrap();
    let synced = read_thread_for(&state, &user, first.master_thread.id.clone())
        .await
        .unwrap();
    let preset_col: Option<String> = user_db(&state, &user, false, {
        let tid = first.master_thread.id.clone();
        move |connection| {
            Ok(connection.query_row(
                "SELECT preset_name FROM threads WHERE id=?1",
                [&tid],
                |row| row.get(0),
            )?)
        }
    })
    .await
    .unwrap();
    assert_eq!(preset_col.as_deref(), Some(VOICE_PRESET_NAME));
    assert_eq!(synced.model, "deepseek-flash");
    assert_eq!(synced.reasoning_effort, "low");
    assert_eq!(
        synced.audio_transcription_model.as_deref(),
        Some("qwen-asr")
    );

    // 3. Master thread settlement emits master_done (with fallback sentences if unstreamed)
    let (mut rx, _guard) = state.voice.subscribe(&user.id);
    voice::on_thread_settled(&state, &user, &synced, "好的，一切正常。").await;
    let done = rx.recv().await.unwrap();
    assert_eq!(done.event_type, "master_done");
    assert_eq!(done.sentences, vec!["好的，一切正常。"]);

    // 4. Non-master thread settlement emits briefing AND appends folded context to master thread
    let worker_thread = create_thread_for(
        &state,
        &user,
        serde_json::from_value(json!({ "title": "后台构建任务" })).unwrap(),
        ThreadOrigin::Web,
    )
    .await
    .unwrap();
    voice::on_thread_settled(
        &state,
        &user,
        &worker_thread,
        "构建全部成功，共 42 个测试通过。",
    )
    .await;
    let briefing = rx.recv().await.unwrap();
    assert_eq!(briefing.event_type, "briefing");
    assert_eq!(briefing.thread_title, "后台构建任务");

    let master_history = history_for(&state, &user, first.master_thread.id.clone(), 0)
        .await
        .unwrap();
    assert!(
        master_history.iter().any(|rec| {
            rec.kind == "activity"
                && rec.payload["type"] == "context"
                && rec.payload["content"]
                    .as_str()
                    .is_some_and(|c| c.contains("后台构建任务") && c.contains("语音简报已播报"))
        }),
        "master thread must retain folded briefing memory"
    );

    // 5. Resetting again creates a fresh master thread while keeping old master thread intact
    let second = voice::reset_master_thread(
        State(state.clone()),
        identity(&user),
        Some(Json(voice::ResetMasterThreadInput {
            language: Some("en".to_owned()),
        })),
    )
    .await
    .unwrap()
    .0;
    assert_ne!(second.master_thread.id, first.master_thread.id);
    assert_eq!(second.master_thread.title, "Voice Desk");
    assert!(
        read_thread_for(&state, &user, first.master_thread.id)
            .await
            .is_ok()
    );
}

#[tokio::test]
async fn voice_barge_in_filters_backchannels_hallucinations_and_records_interruption_context() {
    // 1. Unit checks for empty / ASR hallucinations vs backchannel vs real interruptions
    assert!(voice::is_empty_or_asr_hallucination(""));
    assert!(voice::is_empty_or_asr_hallucination("  ... 。！ "));
    assert!(voice::is_empty_or_asr_hallucination("谢谢观看。"));
    assert!(voice::is_empty_or_asr_hallucination(
        "Thank you for watching!"
    ));
    assert!(!voice::is_empty_or_asr_hallucination("帮我看看构建日志"));

    assert!(voice::is_backchannel_continuation("嗯嗯。"));
    assert!(voice::is_backchannel_continuation("对，"));
    assert!(voice::is_backchannel_continuation("继续说"));
    assert!(voice::is_backchannel_continuation("mm-hmm"));
    assert!(voice::is_backchannel_continuation("go on!"));
    // Explicit stop/interrupt phrases must NEVER be treated as passive backchannels
    assert!(!voice::is_backchannel_continuation("等等"));
    assert!(!voice::is_backchannel_continuation("停一下"));
    assert!(!voice::is_backchannel_continuation("不对"));
    assert!(!voice::is_backchannel_continuation("wait"));
    assert!(!voice::is_backchannel_continuation("stop"));
    assert!(!voice::is_backchannel_continuation("帮我查一下"));

    // 2. End-to-end HTTP check against /api/voice/interrupt and /api/voice/utterance
    let (_root, state) = test_state();
    let user = User {
        id: "voice-barge-user".to_owned(),
        path: state.data_dir.join("voice-barge-user.db"),
    };
    let app = Router::new()
        .route("/api/voice/interrupt", post(voice::interrupt_master_thread))
        .route("/api/voice/utterance", post(voice::utterance))
        .layer(identity(&user))
        .with_state(state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    insert_upstream_with_key(&state, &user, "norm", "http://127.0.0.1:9/v1", "sk-barge").await;
    let client = reqwest::Client::new();

    // Calling /api/voice/interrupt when idle is idempotent and returns ok=true, cancelled=false
    let idle_int: Value = client
        .post(format!("http://{address}/api/voice/interrupt"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(idle_int["ok"], true);
    assert_eq!(idle_int["cancelled"], false);

    // Backchannel during playback returns decision.action="resume_playback" without dispatching
    let form = reqwest::multipart::Form::new()
        .text("text", "嗯嗯")
        .text("was_interrupting", "true")
        .text("language", "zh");
    let backchannel_resp: Value = client
        .post(format!("http://{address}/api/voice/utterance"))
        .multipart(form)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(backchannel_resp["decision"]["action"], "resume_playback");
    assert_eq!(backchannel_resp["dispatched"], false);
    assert_eq!(backchannel_resp["streaming"], false);

    // Real interruption with spoken/unspoken snapshot appends folded interruption context to master thread
    let form2 = reqwest::multipart::Form::new()
        .text("text", "等等，先别部署，先看测试报告")
        .text("was_interrupting", "true")
        .text("interrupted_spoken", "我已经跑完了编译检查。")
        .text("interrupted_unspoken", "接下来准备直接触发生产发布。")
        .text("language", "zh");
    let real_int: Value = client
        .post(format!("http://{address}/api/voice/utterance"))
        .multipart(form2)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(real_int["decision"]["action"], "master_thread");
    assert_eq!(real_int["streaming"], true);
    let master_id = real_int["master_thread_id"].as_str().unwrap().to_owned();

    let history = history_for(&state, &user, master_id.clone(), 0)
        .await
        .unwrap();
    assert!(
        history.iter().any(|rec| {
            rec.kind == "activity"
                && rec.payload["type"] == "context"
                && rec.payload["content"].as_str().is_some_and(|c| {
                    c.contains("语音打断上下文")
                        && c.contains("我已经跑完了编译检查")
                        && c.contains("接下来准备直接触发生产发布")
                })
        }),
        "master thread must record interrupted spoken/unspoken anchor context"
    );

    // Cleanly cancel the test master thread turn via /api/voice/interrupt
    let _ = client
        .post(format!("http://{address}/api/voice/interrupt"))
        .send()
        .await
        .unwrap();
    server.abort();
}

#[test]
fn voice_no_speech_asr_error_detection_matches_empty_audio_rejections_only() {
    assert!(voice::is_no_speech_asr_error(
        "speech-to-text was rejected (HTTP 400): ASR_RESPONSE_HAVE_NO_WORDS (request 01a2916b-05c2-7dca-8075-d7bc38b1f853)"
    ));
    assert!(voice::is_no_speech_asr_error(
        "HTTP 400: NO_SPEECH detected"
    ));
    assert!(voice::is_no_speech_asr_error("audio_too_short"));
    assert!(!voice::is_no_speech_asr_error("HTTP 401: invalid api key"));
    assert!(!voice::is_no_speech_asr_error(
        "HTTP 429: rate limit exceeded"
    ));
}

#[tokio::test]
async fn voice_utterance_silently_handles_upstream_asr_no_words_rejection() {
    let fake_upstream = Router::new().route(
        "/v1/audio/transcriptions",
        post(|| async {
            (
                axum::http::StatusCode::BAD_REQUEST,
                "ASR_RESPONSE_HAVE_NO_WORDS",
            )
        }),
    );
    let upstream_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream_addr = upstream_listener.local_addr().unwrap();
    let upstream_server = tokio::spawn(async move {
        axum::serve(upstream_listener, fake_upstream).await.unwrap();
    });

    let (_root, state) = test_state();
    let user = User {
        id: "voice-asr-empty-user".to_owned(),
        path: state.data_dir.join("voice-asr-empty-user.db"),
    };
    let app = Router::new()
        .route("/api/voice/settings", put(voice::update_settings))
        .route("/api/voice/utterance", post(voice::utterance))
        .layer(identity(&user))
        .with_state(state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    insert_upstream_with_key(
        &state,
        &user,
        "norm",
        &format!("http://{upstream_addr}/v1"),
        "sk-empty",
    )
    .await;

    let mut vp = read_thread_preset(
        State(state.clone()),
        identity(&user),
        AxumPath(VOICE_PRESET_NAME.to_owned()),
    )
    .await
    .unwrap()
    .0
    .settings;
    vp.audio_transcription_model = Some("qwen-asr".to_owned());
    let _ = update_thread_preset(
        State(state.clone()),
        identity(&user),
        AxumPath(VOICE_PRESET_NAME.to_owned()),
        Json(ThreadPresetInput {
            name: None,
            use_when: VOICE_PRESET_USE_WHEN.to_owned(),
            settings: vp,
        }),
    )
    .await
    .unwrap();

    let client = reqwest::Client::new();
    let settings_resp = client
        .put(format!("http://{address}/api/voice/settings"))
        .json(&json!({
            "tts_model": "qwen-tts",
            "tts_voice": "Cherry"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(settings_resp.status(), reqwest::StatusCode::OK);

    // Idle noise: HTTP 200 ignore_ambient (no error banner)
    let wav_part = reqwest::multipart::Part::bytes(b"RIFF\x24\x00\x00\x00WAVE".to_vec())
        .file_name("utterance.wav")
        .mime_str("audio/wav")
        .unwrap();
    let form_idle = reqwest::multipart::Form::new()
        .part("audio", wav_part)
        .text("was_interrupting", "false")
        .text("language", "zh");
    let resp_idle = client
        .post(format!("http://{address}/api/voice/utterance"))
        .multipart(form_idle)
        .send()
        .await
        .unwrap();
    assert_eq!(resp_idle.status(), reqwest::StatusCode::OK);
    let body_idle: Value = resp_idle.json().await.unwrap();
    assert_eq!(body_idle["decision"]["action"], "ignore_ambient");
    assert_eq!(
        body_idle["decision"]["ambient_reason"],
        "no_speech_detected"
    );

    // Soft-interruption noise: HTTP 200 resume_playback
    let wav_part2 = reqwest::multipart::Part::bytes(b"RIFF\x24\x00\x00\x00WAVE".to_vec())
        .file_name("utterance.wav")
        .mime_str("audio/wav")
        .unwrap();
    let form_int = reqwest::multipart::Form::new()
        .part("audio", wav_part2)
        .text("was_interrupting", "true")
        .text("language", "zh");
    let resp_int = client
        .post(format!("http://{address}/api/voice/utterance"))
        .multipart(form_int)
        .send()
        .await
        .unwrap();
    assert_eq!(resp_int.status(), reqwest::StatusCode::OK);
    let body_int: Value = resp_int.json().await.unwrap();
    assert_eq!(body_int["decision"]["action"], "resume_playback");
    assert_eq!(body_int["decision"]["ambient_reason"], "no_speech_detected");

    server.abort();
    upstream_server.abort();
}

#[tokio::test]
async fn voice_utterance_transcribes_once_and_sends_pure_audio_without_duplicate_text() {
    let stt_calls = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let captured_responses = Arc::new(tokio::sync::Mutex::new(Vec::<Value>::new()));
    let stt_calls_for_route = Arc::clone(&stt_calls);
    let captured_for_route = Arc::clone(&captured_responses);

    let fake_upstream = Router::new()
        .route(
            "/v1/audio/transcriptions",
            post(move || {
                let stt_calls_for_route = Arc::clone(&stt_calls_for_route);
                async move {
                    stt_calls_for_route.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                    Json(json!({ "text": "检查一下生产服务是否正常" }))
                }
            }),
        )
        .route(
            "/v1/responses",
            post(move |Json(body): Json<Value>| {
                let captured_for_route = Arc::clone(&captured_for_route);
                async move {
                    captured_for_route.lock().await.push(body);
                    let sse = concat!(
                        "event: response.completed\n",
                        "data: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp-voice-once\",\"status\":\"completed\",\"output\":[{\"type\":\"message\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"生产服务一切正常。\"}]}],\"usage\":{\"input_tokens\":10,\"output_tokens\":8,\"total_tokens\":18}}}\n\n",
                    );
                    (
                        [(axum::http::header::CONTENT_TYPE, "text/event-stream")],
                        sse,
                    )
                }
            }),
        );
    let upstream_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream_addr = upstream_listener.local_addr().unwrap();
    let upstream_server = tokio::spawn(async move {
        axum::serve(upstream_listener, fake_upstream).await.unwrap();
    });

    let (_root, state) = test_state();
    let user = User {
        id: "voice-single-stt-user".to_owned(),
        path: state.data_dir.join("voice-single-stt-user.db"),
    };
    let app = Router::new()
        .route("/api/voice/settings", put(voice::update_settings))
        .route("/api/voice/utterance", post(voice::utterance))
        .layer(identity(&user))
        .with_state(state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    insert_upstream_with_key(
        &state,
        &user,
        "norm",
        &format!("http://{upstream_addr}/v1"),
        "sk-single-stt",
    )
    .await;

    let mut vp = read_thread_preset(
        State(state.clone()),
        identity(&user),
        AxumPath(VOICE_PRESET_NAME.to_owned()),
    )
    .await
    .unwrap()
    .0
    .settings;
    vp.model = "gpt-5.4-mini".to_owned();
    vp.reasoning_effort = "none".to_owned();
    vp.audio_transcription_model = Some("qwen-asr".to_owned());
    let _ = update_thread_preset(
        State(state.clone()),
        identity(&user),
        AxumPath(VOICE_PRESET_NAME.to_owned()),
        Json(ThreadPresetInput {
            name: None,
            use_when: VOICE_PRESET_USE_WHEN.to_owned(),
            settings: vp,
        }),
    )
    .await
    .unwrap();

    let client = reqwest::Client::new();
    let settings_resp = client
        .put(format!("http://{address}/api/voice/settings"))
        .json(&json!({
            "tts_model": "qwen-tts",
            "tts_voice": "Cherry"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(settings_resp.status(), reqwest::StatusCode::OK);

    let wav_part = reqwest::multipart::Part::bytes(b"RIFF\x24\x00\x00\x00WAVEfmt-once".to_vec())
        .file_name("utterance.wav")
        .mime_str("audio/wav")
        .unwrap();
    let form = reqwest::multipart::Form::new()
        .part("audio", wav_part)
        .text("was_interrupting", "false")
        .text("language", "zh");
    let resp = client
        .post(format!("http://{address}/api/voice/utterance"))
        .multipart(form)
        .send()
        .await
        .unwrap();
    assert_eq!(resp.status(), reqwest::StatusCode::OK);
    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["decision"]["action"], "master_thread");
    let master_id = body["master_thread_id"].as_str().unwrap().to_owned();

    // Wait until the Voice Master Thread turn finishes completely.
    for _ in 0..100 {
        let t = read_thread_for(&state, &user, master_id.clone())
            .await
            .unwrap();
        if t.status != "running" {
            assert_eq!(
                t.audio_transcription_model.as_deref(),
                Some("qwen-asr"),
                "Voice Master Thread must sync audio_transcription_model from Voice Desk STT setting"
            );
            break;
        }
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    // Strictly 1 STT call across both ingress gate and background master thread execution.
    assert_eq!(
        stt_calls.load(std::sync::atomic::Ordering::SeqCst),
        1,
        "utterance + master thread must never call STT twice for the same clip"
    );

    // Stored input record has ONLY the single input_audio part (no duplicate input_text).
    let history = history_for(&state, &user, master_id.clone(), 0)
        .await
        .unwrap();
    let input_record = history
        .iter()
        .find(|record| record.kind == "input")
        .expect("master thread must store user input record");
    let parts = input_record.payload["content"].as_array().unwrap();
    assert_eq!(parts.len(), 1);
    assert_eq!(parts[0]["type"], "input_audio");
    assert_eq!(parts[0]["transcript"], "检查一下生产服务是否正常");

    // Upstream /v1/responses request contains the transcript exactly ONCE (not duplicated).
    let responses = captured_responses.lock().await;
    assert_eq!(responses.len(), 1);
    let serialized = responses[0]["input"].to_string();
    assert_eq!(
        serialized.matches("检查一下生产服务是否正常").count(),
        1,
        "compiled model prompt must include the user's spoken transcript exactly once"
    );

    server.abort();
    upstream_server.abort();
}

#[test]
fn filler_decision_helpers_enforce_whitelist_confidence_and_audio_support() {
    assert!(voice::decision_model_supports_audio("gemini-decision-1"));
    assert!(voice::decision_model_supports_audio(
        "google/gemini-decision-2"
    ));
    assert!(voice::decision_model_supports_audio("clef-omni"));
    assert!(!voice::decision_model_supports_audio("jev-1.14"));
    assert!(!voice::decision_model_supports_audio("gpt-6-luna-decision"));

    assert_eq!(voice::audio_format_from_media_type("audio/wav"), "wav");
    assert_eq!(
        voice::audio_format_from_media_type("audio/x-wav; codecs=pcm"),
        "wav"
    );
    assert_eq!(voice::audio_format_from_media_type("audio/mpeg"), "mp3");
    assert_eq!(
        voice::audio_format_from_media_type("audio/webm;codecs=opus"),
        "webm"
    );

    // High-confidence whitelisted bucket passes
    assert_eq!(
        voice::parse_filler_decision_bucket(&json!({
            "answers": {
                "filler": {
                    "type": "choice",
                    "choice": "check_lookup",
                    "confidence": 0.88,
                    "probabilities": { "check_lookup": 0.88, "none": 0.05 }
                }
            }
        })),
        "check_lookup"
    );
    // Low confidence (< 0.70) falls back to none
    assert_eq!(
        voice::parse_filler_decision_bucket(&json!({
            "answers": {
                "filler": {
                    "type": "choice",
                    "choice": "execute_action",
                    "confidence": 0.52,
                    "probabilities": { "execute_action": 0.52, "none": 0.40 }
                }
            }
        })),
        "none"
    );
    // Unknown choice falls back to none
    assert_eq!(
        voice::parse_filler_decision_bucket(&json!({
            "answers": {
                "filler": {
                    "type": "choice",
                    "choice": "unexpected_bucket",
                    "confidence": 0.99
                }
            }
        })),
        "none"
    );
    // Missing confidence falls back to probabilities[choice]
    assert_eq!(
        voice::parse_filler_decision_bucket(&json!({
            "answers": {
                "filler": {
                    "type": "choice",
                    "choice": "think_analyze",
                    "probabilities": { "think_analyze": 0.81 }
                }
            }
        })),
        "think_analyze"
    );
}

#[tokio::test]
async fn voice_utterance_runs_parallel_audio_filler_decision_and_handles_text_and_disabled() {
    let decision_requests = Arc::new(tokio::sync::Mutex::new(Vec::<Value>::new()));
    let decision_requests_cb = decision_requests.clone();
    let decision_status = Arc::new(std::sync::atomic::AtomicU16::new(200));
    let decision_status_cb = decision_status.clone();

    let fake_upstream = Router::new()
        .route(
            "/v1/audio/transcriptions",
            post(|| async {
                Json(json!({ "text": "帮我看看生产服务器磁盘还剩多少" }))
            }),
        )
        .route(
            "/v1/decisions",
            post(move |Json(body): Json<Value>| {
                let captured = decision_requests_cb.clone();
                let status = decision_status_cb.clone();
                async move {
                    captured.lock().await.push(body);
                    let code = status.load(std::sync::atomic::Ordering::SeqCst);
                    if code != 200 {
                        return (
                            axum::http::StatusCode::INTERNAL_SERVER_ERROR,
                            Json(json!({ "error": "upstream_boom" })),
                        );
                    }
                    (
                        axum::http::StatusCode::OK,
                        Json(json!({
                            "object": "decision",
                            "model": "gemini-decision-1",
                            "answers": {
                                "filler": {
                                    "type": "choice",
                                    "choice": "check_lookup",
                                    "confidence": 0.94,
                                    "probabilities": {
                                        "check_lookup": 0.94,
                                        "none": 0.03
                                    }
                                }
                            }
                        })),
                    )
                }
            }),
        )
        .route(
            "/v1/responses",
            post(|| async {
                let sse = "event: response.output_text.delta\ndata: {\"type\":\"response.output_text.delta\",\"delta\":\"磁盘充足。\"}\n\nevent: response.completed\ndata: {\"type\":\"response.completed\",\"response\":{\"id\":\"resp_filler\",\"status\":\"completed\",\"output\":[{\"type\":\"message\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"磁盘充足。\"}]}],\"usage\":{\"input_tokens\":10,\"output_tokens\":4}}}\n\n";
                (
                    [(axum::http::header::CONTENT_TYPE, "text/event-stream")],
                    sse,
                )
            }),
        );
    let upstream_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream_addr = upstream_listener.local_addr().unwrap();
    let upstream_server = tokio::spawn(async move {
        axum::serve(upstream_listener, fake_upstream).await.unwrap();
    });

    let (_root, state) = test_state();
    let user = User {
        id: "voice-filler-decision-user".to_owned(),
        path: state.data_dir.join("voice-filler-decision-user.db"),
    };
    let app = Router::new()
        .route("/api/voice/settings", put(voice::update_settings))
        .route("/api/voice/utterance", post(voice::utterance))
        .layer(identity(&user))
        .with_state(state.clone());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        axum::serve(listener, app).await.unwrap();
    });

    insert_upstream_with_key(
        &state,
        &user,
        "norm",
        &format!("http://{upstream_addr}/v1"),
        "sk-filler-test",
    )
    .await;

    let mut vp = read_thread_preset(
        State(state.clone()),
        identity(&user),
        AxumPath(VOICE_PRESET_NAME.to_owned()),
    )
    .await
    .unwrap()
    .0
    .settings;
    vp.model = "gpt-5.4-mini".to_owned();
    vp.reasoning_effort = "none".to_owned();
    vp.audio_transcription_model = Some("qwen-asr".to_owned());
    let _ = update_thread_preset(
        State(state.clone()),
        identity(&user),
        AxumPath(VOICE_PRESET_NAME.to_owned()),
        Json(ThreadPresetInput {
            name: None,
            use_when: VOICE_PRESET_USE_WHEN.to_owned(),
            settings: vp,
        }),
    )
    .await
    .unwrap();

    let client = reqwest::Client::new();
    // 1. Default filler_decision_model is gemini-decision-1 -> audio WAV sent directly as input_audio
    let settings_resp = client
        .put(format!("http://{address}/api/voice/settings"))
        .json(&json!({
            "tts_model": "qwen-tts",
            "tts_voice": "Cherry"
        }))
        .send()
        .await
        .unwrap();
    assert_eq!(settings_resp.status(), reqwest::StatusCode::OK);
    let settings_json: Value = settings_resp.json().await.unwrap();
    assert_eq!(settings_json["filler_decision_model"], "gemini-decision-1");

    let send_wav = |client: &reqwest::Client| {
        let wav_part =
            reqwest::multipart::Part::bytes(b"RIFF\x24\x00\x00\x00WAVEfmt-filler".to_vec())
                .file_name("utterance.wav")
                .mime_str("audio/wav")
                .unwrap();
        let form = reqwest::multipart::Form::new()
            .part("audio", wav_part)
            .text("was_interrupting", "false")
            .text("language", "zh");
        client
            .post(format!("http://{address}/api/voice/utterance"))
            .multipart(form)
            .send()
    };

    let resp = send_wav(&client).await.unwrap();
    assert_eq!(resp.status(), reqwest::StatusCode::OK);
    let body: Value = resp.json().await.unwrap();
    assert_eq!(body["decision"]["action"], "master_thread");
    assert_eq!(body["filler_bucket"], "check_lookup");
    {
        let reqs = decision_requests.lock().await;
        assert_eq!(reqs.len(), 1);
        assert_eq!(reqs[0]["model"], "gemini-decision-1");
        assert_eq!(reqs[0]["state"][0]["type"], "input_audio");
        assert_eq!(reqs[0]["state"][0]["input_audio"]["format"], "wav");
    }

    // 2. Upstream /v1/decisions 500 degrades gracefully to "none" without breaking enqueue
    decision_status.store(500, std::sync::atomic::Ordering::SeqCst);
    let resp_err = send_wav(&client).await.unwrap();
    assert_eq!(resp_err.status(), reqwest::StatusCode::OK);
    let body_err: Value = resp_err.json().await.unwrap();
    assert_eq!(body_err["decision"]["action"], "master_thread");
    assert_eq!(body_err["filler_bucket"], "none");

    // 3. Text-only decision model (jev-1.14) sends transcript text state instead of input_audio
    decision_status.store(200, std::sync::atomic::Ordering::SeqCst);
    client
        .put(format!("http://{address}/api/voice/settings"))
        .json(&json!({ "filler_decision_model": "jev-1.14" }))
        .send()
        .await
        .unwrap();
    let resp_text = send_wav(&client).await.unwrap();
    assert_eq!(resp_text.status(), reqwest::StatusCode::OK);
    let body_text: Value = resp_text.json().await.unwrap();
    assert_eq!(body_text["filler_bucket"], "check_lookup");
    {
        let reqs = decision_requests.lock().await;
        let last = reqs.last().unwrap();
        assert_eq!(last["model"], "jev-1.14");
        assert_eq!(last["state"], "帮我看看生产服务器磁盘还剩多少");
    }

    // 4. Empty filler_decision_model disables /v1/decisions completely (0 extra calls)
    let count_before_disable = decision_requests.lock().await.len();
    client
        .put(format!("http://{address}/api/voice/settings"))
        .json(&json!({ "filler_decision_model": "" }))
        .send()
        .await
        .unwrap();
    let resp_off = send_wav(&client).await.unwrap();
    assert_eq!(resp_off.status(), reqwest::StatusCode::OK);
    let body_off: Value = resp_off.json().await.unwrap();
    assert_eq!(body_off["filler_bucket"], "none");
    assert_eq!(decision_requests.lock().await.len(), count_before_disable);

    server.abort();
    upstream_server.abort();
}

#[tokio::test]
async fn voice_master_thread_auto_loads_voice_interaction_manual_alongside_defaults() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "voice-master-manual-user").unwrap();
    insert_upstream_with_key(&state, &user, "norm", "http://127.0.0.1:9/v1", "sk-test").await;
    let user_manual_id = "22222222-2222-4222-8222-222222222222";
    user_db(&state, &user, true, move |connection| {
        connection.execute(
            "INSERT INTO manuals(id,name,description,content,parent_id) VALUES(?,?,?,?,NULL)",
            params![user_manual_id, "Local Prefs", "Always read", "local body"],
        )?;
        let mut defaults = load_default_preset(connection)?;
        defaults.initial_manual_ids = vec![user_manual_id.to_owned()];
        let encoded = serde_json::to_string(&defaults).unwrap();
        let timestamp = now();
        connection.execute(
            "INSERT INTO thread_presets(name,settings,use_when,created_at,updated_at) VALUES(?1,?2,?3,?4,?4)
             ON CONFLICT(name) DO UPDATE SET settings=excluded.settings,use_when=excluded.use_when,updated_at=excluded.updated_at",
            params![DEFAULT_PRESET_NAME, &encoded, DEFAULT_PRESET_USE_WHEN, timestamp],
        )?;
        Ok(())
    })
    .await
    .unwrap();

    let created = voice::reset_master_thread(
        State(state.clone()),
        identity(&user),
        Some(Json(voice::ResetMasterThreadInput {
            language: Some("zh".to_owned()),
        })),
    )
    .await
    .unwrap()
    .0;
    let tid = created.master_thread.id.clone();
    let (initial_ids, loaded_ids): (Vec<String>, Vec<String>) =
        user_db(&state, &user, false, move |connection| {
            let thread = load_thread(connection, &tid)?;
            let mut stmt = connection.prepare(
                "SELECT manual_id FROM thread_manual_loads WHERE thread_id=? ORDER BY manual_id",
            )?;
            let rows = stmt.query_map([&tid], |row| row.get::<_, String>(0))?;
            let loaded = rows.collect::<std::result::Result<Vec<_>, _>>()?;
            Ok((thread.initial_manual_ids, loaded))
        })
        .await
        .unwrap();
    assert_eq!(
        initial_ids,
        vec![
            user_manual_id.to_owned(),
            common_manuals::VOICE_MANUAL_ID.to_owned()
        ]
    );
    assert!(loaded_ids.contains(&user_manual_id.to_owned()));
    assert!(loaded_ids.contains(&common_manuals::VOICE_MANUAL_ID.to_owned()));
}

#[tokio::test]
async fn voice_preset_is_builtin_protected_and_schema_77_migrates_legacy_voice_settings() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "voice-preset-migration-user").unwrap();

    // 1. Built-in `voice` preset cannot be deleted or renamed
    let del_err = delete_thread_preset(
        State(state.clone()),
        identity(&user),
        AxumPath(VOICE_PRESET_NAME.to_owned()),
    )
    .await
    .unwrap_err();
    assert_eq!(del_err.status, StatusCode::BAD_REQUEST);

    let vp = read_thread_preset(
        State(state.clone()),
        identity(&user),
        AxumPath(VOICE_PRESET_NAME.to_owned()),
    )
    .await
    .unwrap()
    .0;
    assert!(vp.builtin);
    assert_eq!(vp.name, VOICE_PRESET_NAME);
    assert_eq!(vp.settings.reasoning_effort, "none");
    assert!(
        vp.settings
            .initial_manual_ids
            .iter()
            .any(|id| id == common_manuals::VOICE_MANUAL_ID)
    );

    let rename_err = update_thread_preset(
        State(state.clone()),
        identity(&user),
        AxumPath(VOICE_PRESET_NAME.to_owned()),
        Json(ThreadPresetInput {
            name: Some("voice-renamed".to_owned()),
            use_when: VOICE_PRESET_USE_WHEN.to_owned(),
            settings: vp.settings.clone(),
        }),
    )
    .await
    .unwrap_err();
    assert_eq!(rename_err.status, StatusCode::BAD_REQUEST);

    // 2. Simulate a Schema 76 database with customized stt_model/router_model/router_reasoning_effort/input_mode
    user_db(&state, &user, true, |connection| {
        connection.execute_batch(
            r#"DELETE FROM thread_presets WHERE name='voice';
               DROP TABLE voice_settings;
               CREATE TABLE voice_settings (
                 id INTEGER PRIMARY KEY CHECK(id=1),
                 stt_model TEXT NOT NULL DEFAULT '',
                 tts_model TEXT NOT NULL DEFAULT '',
                 tts_voice TEXT NOT NULL DEFAULT '',
                 router_model TEXT NOT NULL DEFAULT '',
                 router_reasoning_effort TEXT NOT NULL DEFAULT 'none' CHECK(router_reasoning_effort IN ('none','low','medium','high','xhigh','max')),
                 presence_mode TEXT NOT NULL DEFAULT 'solo' CHECK(presence_mode IN ('solo','shared')),
                 wake_words TEXT NOT NULL DEFAULT '["Cybion","赛比翁"]',
                 input_mode TEXT NOT NULL DEFAULT 'vad' CHECK(input_mode IN ('vad','ptt')),
                 master_thread_id TEXT NOT NULL DEFAULT '',
                 filler_decision_model TEXT NOT NULL DEFAULT 'gemini-decision-1',
                 updated_at INTEGER NOT NULL DEFAULT 0
               );
               INSERT INTO voice_settings(id,stt_model,tts_model,tts_voice,router_model,router_reasoning_effort,presence_mode,wake_words,input_mode,master_thread_id,filler_decision_model,updated_at)
               VALUES(1,'whisper-legacy','qwen3-tts-flash','Cherry','gpt-5-voice','medium','shared','["Cybion"]','ptt','','gemini-decision-1',12345);
               PRAGMA user_version = 76;"#,
        )?;
        ensure_user_schema(connection)?;
        assert_eq!(
            connection.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))?,
            USER_SCHEMA_VERSION
        );
        // Legacy columns must be gone
        let legacy_cols: i64 = connection.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('voice_settings') WHERE name IN ('stt_model','router_model','router_reasoning_effort','input_mode')",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(legacy_cols, 0);
        Ok(())
    })
    .await
    .unwrap();

    // Backfilled into the built-in `voice` preset while acoustic settings stay intact
    let migrated_preset = read_thread_preset(
        State(state.clone()),
        identity(&user),
        AxumPath(VOICE_PRESET_NAME.to_owned()),
    )
    .await
    .unwrap()
    .0;
    assert_eq!(migrated_preset.settings.model, "gpt-5-voice");
    assert_eq!(migrated_preset.settings.reasoning_effort, "medium");
    assert_eq!(
        migrated_preset
            .settings
            .audio_transcription_model
            .as_deref(),
        Some("whisper-legacy")
    );
    assert!(
        migrated_preset
            .settings
            .initial_manual_ids
            .iter()
            .any(|id| id == common_manuals::VOICE_MANUAL_ID)
    );

    let migrated_voice = voice::read_settings(State(state.clone()), identity(&user))
        .await
        .unwrap()
        .0;
    assert_eq!(migrated_voice.effective_stt_model, "whisper-legacy");
    assert_eq!(migrated_voice.effective_router_model, "gpt-5-voice");
    assert_eq!(migrated_voice.router_reasoning_effort, "medium");
    assert_eq!(migrated_voice.tts_model, "qwen3-tts-flash");
    assert_eq!(migrated_voice.tts_voice, "Cherry");
    assert_eq!(migrated_voice.presence_mode, "shared");
}

#[tokio::test]
async fn thread_voice_session_blackbox_encapsulates_decision_fillers_tts_and_api_key_auth() {
    use axum::{Router, body::Body, routing::post};
    use std::sync::atomic::{AtomicUsize, Ordering};

    let tts_hits = Arc::new(AtomicUsize::new(0));
    let decision_hits = Arc::new(AtomicUsize::new(0));
    let tts_hits_srv = Arc::clone(&tts_hits);
    let decision_hits_srv = Arc::clone(&decision_hits);

    let mock_upstream = Router::new()
        .route(
            "/audio/transcriptions",
            post(|| async { Json(json!({ "text": "帮我查一下部署状态" })) }),
        )
        .route(
            "/decisions",
            post(move || {
                let decision_hits = Arc::clone(&decision_hits_srv);
                async move {
                    decision_hits.fetch_add(1, Ordering::SeqCst);
                    Json(json!({
                        "answers": {
                            "filler": {
                                "choice": "check_lookup",
                                "confidence": 0.96
                            }
                        }
                    }))
                }
            }),
        )
        .route(
            "/audio/speech",
            post(move |Json(body): Json<Value>| {
                let tts_hits = Arc::clone(&tts_hits_srv);
                async move {
                    tts_hits.fetch_add(1, Ordering::SeqCst);
                    let input = body.get("input").and_then(Value::as_str).unwrap_or("ok");
                    let bytes = format!("WAV:{input}").into_bytes();
                    axum::response::Response::builder()
                        .status(StatusCode::OK)
                        .header(header::CONTENT_TYPE, "audio/wav")
                        .body(Body::from(bytes))
                        .unwrap()
                }
            }),
        )
        .route(
            "/responses",
            post(|| async {
                let body = "event: response.completed\ndata: {\"response\":{\"id\":\"r1\",\"status\":\"completed\",\"output\":[{\"type\":\"message\",\"role\":\"assistant\",\"content\":[{\"type\":\"output_text\",\"text\":\"部署状态正常。\"}]}]}}\n\n";
                axum::response::Response::builder()
                    .status(StatusCode::OK)
                    .header(header::CONTENT_TYPE, "text/event-stream")
                    .body(Body::from(body))
                    .unwrap()
            }),
        );

    let upstream_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let upstream_addr = upstream_listener.local_addr().unwrap();
    let upstream_server = tokio::spawn(async move {
        let _ = axum::serve(upstream_listener, mock_upstream).await;
    });

    let (_dir, state) = test_state();
    let user = User {
        id: "voice-api-user".to_owned(),
        path: state.data_dir.join("voice-api-user.db"),
    };
    let key_caller = axum::Extension(Caller {
        user: user.clone(),
        credential: Credential::Key {
            id: "key-third-party".to_owned(),
        },
    });

    insert_upstream_with_key(
        &state,
        &user,
        "norm",
        &format!("http://{upstream_addr}"),
        "norm-test-key",
    )
    .await;

    let mut preset = read_thread_preset(
        State(state.clone()),
        identity(&user),
        AxumPath(VOICE_PRESET_NAME.to_owned()),
    )
    .await
    .unwrap()
    .0
    .settings;
    preset.audio_transcription_model = Some("whisper-test".to_owned());
    let _ = update_thread_preset(
        State(state.clone()),
        identity(&user),
        AxumPath(VOICE_PRESET_NAME.to_owned()),
        Json(ThreadPresetInput {
            name: Some(VOICE_PRESET_NAME.to_owned()),
            use_when: "Voice dialogue preset".to_owned(),
            settings: preset,
        }),
    )
    .await
    .unwrap();

    let _ = voice::update_settings(
        State(state.clone()),
        identity(&user),
        Json(voice::UpdateVoiceSettingsInput {
            tts_model: Some("tts-test".to_owned()),
            tts_voice: Some("Cherry".to_owned()),
            presence_mode: None,
            wake_words: None,
            filler_decision_model: Some("gemini-decision-1".to_owned()),
        }),
    )
    .await
    .unwrap();

    // Step 1 (external contract): create two ordinary threads using an API key
    let thread_a = create_thread(
        State(state.clone()),
        key_caller.clone(),
        Json(
            serde_json::from_value(json!({ "preset": "voice", "title": "Partner Voice A" }))
                .unwrap(),
        ),
    )
    .await
    .unwrap()
    .0;
    let thread_b = create_thread(
        State(state.clone()),
        key_caller.clone(),
        Json(
            serde_json::from_value(json!({ "preset": "voice", "title": "Partner Voice B" }))
                .unwrap(),
        ),
    )
    .await
    .unwrap()
    .0;
    assert!(!thread_a.workspace_control);

    // Zero idle cost: without subscribers, StreamEmitter stays None
    assert!(
        voice::StreamEmitter::maybe_new(&state, &user, &thread_a.id, &thread_a.title, Some(1))
            .is_none()
    );

    // Step 2: subscribe to thread A and thread B separately
    let (mut rx_a, guard_a) = state.voice.sessions.subscribe(&user.id, &thread_a.id, "zh");
    let (mut rx_b, guard_b) = state.voice.sessions.subscribe(&user.id, &thread_b.id, "zh");

    let app = Router::new()
        .route(
            "/api/threads/{id}/voice/utterance",
            post(voice_session::thread_utterance),
        )
        .route(
            "/api/threads/{id}/voice/interrupt",
            post(voice_session::thread_interrupt),
        )
        .layer(key_caller.clone())
        .with_state(state.clone());
    let app_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let app_addr = app_listener.local_addr().unwrap();
    let app_server = tokio::spawn(async move {
        axum::serve(app_listener, app).await.unwrap();
    });

    let client = reqwest::Client::new();
    let part = reqwest::multipart::Part::bytes(b"RIFF0000WAVEfmt ".to_vec())
        .file_name("clip.wav")
        .mime_str("audio/wav")
        .unwrap();
    let form = reqwest::multipart::Form::new()
        .part("audio", part)
        .text("language", "zh");
    let res = client
        .post(format!(
            "http://{app_addr}/api/threads/{}/voice/utterance",
            thread_a.id
        ))
        .multipart(form)
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), StatusCode::OK);
    let payload: Value = res.json().await.unwrap();

    // Contract: zero leakage of decision model / filler internals
    assert_eq!(payload["accepted"], json!(true));
    assert_eq!(payload["resumed_playback"], json!(false));
    assert_eq!(payload["ignored"], json!(false));
    assert_eq!(payload["transcript"], json!("帮我查一下部署状态"));
    assert_eq!(payload["thread_id"], json!(thread_a.id));
    let turn_id = payload["turn_id"].as_str().unwrap().to_owned();
    assert!(payload.get("filler_bucket").is_none());
    assert!(payload.get("decision").is_none());
    assert!(decision_hits.load(Ordering::SeqCst) >= 1);

    // Emit live sentences and finish turn on thread A
    let mut emitter = voice::StreamEmitter::maybe_new(
        &state,
        &user,
        &thread_a.id,
        &thread_a.title,
        Some(turn_id.parse::<i64>().unwrap()),
    )
    .expect("thread subscriber activates StreamEmitter");
    emitter.push_delta("第一句已经查好。第二句部署完全正常。");
    emitter.flush();
    voice::on_thread_settled(
        &state,
        &user,
        &thread_a,
        "第一句已经查好。第二句部署完全正常。",
    )
    .await;

    // Collect ordered events on thread A until `done`
    let mut speeches = Vec::new();
    let mut saw_done = false;
    for _ in 0..20 {
        let ev = tokio::time::timeout(Duration::from_secs(3), rx_a.recv())
            .await
            .expect("expected voice event")
            .expect("channel open");
        assert_eq!(ev.thread_id, thread_a.id);
        match ev.event_type.as_str() {
            "speech" => speeches.push(ev),
            "done" => {
                saw_done = true;
                break;
            }
            _ => {}
        }
    }
    assert!(saw_done, "done must arrive after all speech frames");
    // Expected 3 speech frames in strict order: opening filler + 2 streamed sentences
    assert_eq!(speeches.len(), 3);
    assert_eq!(speeches[0].seq, Some(1));
    assert_eq!(speeches[1].seq, Some(2));
    assert_eq!(speeches[2].seq, Some(3));
    assert_eq!(speeches[0].text.as_deref(), Some("好的，我查一下。"));
    assert_eq!(speeches[1].text.as_deref(), Some("第一句已经查好。"));
    assert_eq!(speeches[2].text.as_deref(), Some("第二句部署完全正常。"));
    for speech in &speeches {
        assert_eq!(speech.media_type.as_deref(), Some("audio/wav"));
        assert!(
            speech
                .audio_base64
                .as_deref()
                .is_some_and(|b| !b.is_empty())
        );
    }

    // Thread B remained 100% isolated (zero leaked events)
    assert!(rx_b.try_recv().is_err());

    // Backchannel during barge-in returns resumed_playback=true without dispatching
    let bc_form = reqwest::multipart::Form::new()
        .text("text", "嗯嗯")
        .text("was_interrupting", "true");
    let bc_json: Value = client
        .post(format!(
            "http://{app_addr}/api/threads/{}/voice/utterance",
            thread_a.id
        ))
        .multipart(bc_form)
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(bc_json["accepted"], json!(false));
    assert_eq!(bc_json["resumed_playback"], json!(true));

    // Interrupt endpoint works with API key and returns 404 on unknown thread
    let int_res = client
        .post(format!(
            "http://{app_addr}/api/threads/{}/voice/interrupt",
            thread_a.id
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(int_res.status(), StatusCode::OK);

    let missing_res = client
        .post(format!(
            "http://{app_addr}/api/threads/nonexistent-thread/voice/interrupt"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(missing_res.status(), StatusCode::NOT_FOUND);

    assert!(tts_hits.load(Ordering::SeqCst) >= 3);

    state
        .voice
        .sessions
        .unsubscribe(&user.id, &thread_a.id, guard_a.subscriber_id_for_test());
    state
        .voice
        .sessions
        .unsubscribe(&user.id, &thread_b.id, guard_b.subscriber_id_for_test());
    assert!(!state.voice.sessions.has_subscribers(&user.id, &thread_a.id));

    app_server.abort();
    upstream_server.abort();
}

#[test]
fn voice_wake_match_detail_detects_exact_short_false_wake_and_near_miss() {
    let words = vec!["Cybion".to_owned(), "赛比翁".to_owned()];

    let hit = voice_metrics::evaluate_wake_match("赛比翁帮我查一下今天的日志", &words);
    assert!(hit.matched);
    assert_eq!(hit.matched_word.as_deref(), Some("赛比翁"));
    assert!(hit.remaining_chars > 1);
    assert!(!hit.near_miss);

    let bare_call = voice_metrics::evaluate_wake_match("赛比翁。", &words);
    assert!(bare_call.matched);
    assert_eq!(bare_call.remaining_chars, 0);

    let near_zh = voice_metrics::evaluate_wake_match("赛比昂帮我查一下状态", &words);
    assert!(!near_zh.matched);
    assert!(near_zh.near_miss);

    let near_en = voice_metrics::evaluate_wake_match("hey cybian check the build", &words);
    assert!(!near_en.matched);
    assert!(near_en.near_miss);

    let unrelated = voice_metrics::evaluate_wake_match("中午我们去吃拉面吧", &words);
    assert!(!unrelated.matched);
    assert!(!unrelated.near_miss);
}

#[test]
fn voice_filler_decision_detail_separates_low_confidence_model_none_and_ok() {
    let ok = voice::parse_filler_decision_detail(&json!({
        "answers": { "filler": { "choice": "check_lookup", "confidence": 0.88 } }
    }));
    assert_eq!(ok.outcome, "ok");
    assert_eq!(ok.bucket, "check_lookup");
    assert_eq!(ok.confidence, Some(0.88));

    let low = voice::parse_filler_decision_detail(&json!({
        "answers": { "filler": { "choice": "execute_action", "confidence": 0.52 } }
    }));
    assert_eq!(low.outcome, "low_confidence");
    assert_eq!(low.bucket, "none");
    assert_eq!(low.raw_choice.as_deref(), Some("execute_action"));

    let model_none = voice::parse_filler_decision_detail(&json!({
        "answers": { "filler": { "choice": "none", "confidence": 0.95 } }
    }));
    assert_eq!(model_none.outcome, "model_none");
    assert_eq!(model_none.bucket, "none");

    let malformed = voice::parse_filler_decision_detail(&json!({ "answers": {} }));
    assert_eq!(malformed.outcome, "decode_error");
    assert_eq!(malformed.bucket, "none");
}

#[tokio::test]
async fn voice_metrics_and_telemetry_endpoints_enforce_admin_and_aggregate_funnel() {
    let (root, state) = test_state();
    let admin = User {
        id: "admin-voice-metrics".to_owned(),
        path: state.data_dir.join("admin-voice-metrics.db"),
    };
    let regular = User {
        id: "user-voice-metrics".to_owned(),
        path: state.data_dir.join("user-voice-metrics.db"),
    };
    assert!(is_admin(&state, &admin.id, true).await.unwrap());

    // Non-admin cannot read cross-tenant metrics.
    let err = voice_metrics::read_metrics(State(state.clone()), identity(&regular))
        .await
        .unwrap_err();
    assert_eq!(err.status, StatusCode::FORBIDDEN);

    // Any authenticated user can submit frontend telemetry events.
    let batch: voice_metrics::TelemetryBatchInput = serde_json::from_value(json!({
        "events": [
            { "kind": "wake_funnel", "presence_mode": "shared", "window_state": "cold", "stage": "cold_speech_start" },
            { "kind": "wake_funnel", "presence_mode": "shared", "window_state": "cold", "stage": "cold_segment_emitted", "voiced_ms": 620, "audio_bytes": 19840 },
            { "kind": "hot_window", "action": "opened", "chime_status": "played", "remaining_ms": 45000 },
            { "kind": "hot_window", "action": "cleared_refresh", "chime_status": "none", "remaining_ms": 21000 },
            { "kind": "filler_playback", "outcome": "played", "bucket": "check_lookup", "turn_id": "10" },
            { "kind": "filler_playback", "outcome": "preempted_by_reply", "bucket": "think_analyze", "turn_id": "11" },
            { "kind": "filler_playback", "outcome": "dropped_cache_miss", "bucket": "execute_action", "turn_id": "12" },
            { "kind": "filler_playback", "outcome": "decision_none", "bucket": "none", "turn_id": "13" }
        ]
    }))
    .unwrap();
    let resp =
        voice_metrics::ingest_telemetry(State(state.clone()), identity(&regular), Json(batch))
            .await
            .unwrap();
    assert_eq!(resp.0["accepted"], 8);

    // Record backend STT, decision, and turn latency metrics.
    state.voice.metrics.record_stt(
        "desk",
        "ok",
        "cold",
        "gpt-4o-mini-transcribe",
        16000,
        3840,
        12,
    );
    state
        .voice
        .metrics
        .record_filler_decision(voice_metrics::FillerDecisionRecord {
            surface: "desk",
            branch: "audio_parallel",
            outcome: "grace_timeout",
            bucket: "none",
            model: "gemini-decision-1",
            raw_choice: None,
            confidence: None,
            http_status: None,
            latency_ms: Some(200),
            invoked: true,
        });
    let started = std::time::Instant::now();
    state.voice.metrics.record_turn_enqueued(
        &regular.id,
        "thread-voice-1",
        10,
        "desk",
        started,
        started,
        Some(3840),
        "check_lookup",
    );
    state
        .voice
        .metrics
        .record_turn_first_token(&regular.id, "thread-voice-1", 10);
    state
        .voice
        .metrics
        .record_turn_first_sentence(&regular.id, "thread-voice-1", 10);

    let Json(snapshot) = voice_metrics::read_metrics(State(state.clone()), identity(&admin))
        .await
        .unwrap();
    assert_eq!(snapshot.filler_decision.total, 1);
    assert_eq!(snapshot.filler_decision.timeout_count, 1);
    assert_eq!(snapshot.filler_playback.triggered, 3);
    assert_eq!(snapshot.filler_playback.played, 1);
    assert_eq!(snapshot.filler_playback.preempted, 1);
    assert_eq!(snapshot.filler_playback.dropped, 1);
    assert_eq!(snapshot.latency.stt_total, 1);
    assert_eq!(snapshot.latency.stt_ms.max_ms, 3840);
    assert_eq!(snapshot.latency.ttft_ms.count, 1);
    assert_eq!(snapshot.latency.ttfs_ms.count, 1);
    assert_eq!(snapshot.wake.chime_played, 1);
    assert_eq!(
        snapshot.wake.hot_window_events.get("cleared_refresh"),
        Some(&1)
    );

    // Verify snapshot JSON file persistence works atomically.
    let snap_file = root.path().join("voice-metrics.json");
    state.voice.metrics.persist_snapshot_to(&snap_file).unwrap();
    let parsed: Value =
        serde_json::from_str(&std::fs::read_to_string(&snap_file).unwrap()).unwrap();
    assert_eq!(parsed["wake"]["chime_played"], 1);
    assert_eq!(parsed["latency"]["stt_total"], 1);
}
