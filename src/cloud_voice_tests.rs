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

#[test]
fn voice_router_parser_extracts_fenced_json_and_fills_defaults() {
    let fenced = "```json\n{\"action\":\"append_input\",\"reply\":\"好的，发给当前线程。\"}\n```";
    let parsed = voice::parse_router_decision(fenced, "继续跑测试", Some("thread-1"));
    assert_eq!(parsed.action, "append_input");
    assert_eq!(parsed.thread_id.as_deref(), Some("thread-1"));
    assert_eq!(parsed.prompt.as_deref(), Some("继续跑测试"));
    assert_eq!(parsed.reply, "好的，发给当前线程。");

    let fallback = voice::parse_router_decision("一切正常，没有运行中的线程。", "状态", None);
    assert_eq!(fallback.action, "answer_directly");
    assert!(fallback.reply.contains("一切正常"));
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
    assert_eq!(initial.input_mode, "vad");
    assert_eq!(initial.router_reasoning_effort, "none");

    insert_upstream_with_key(&state, &user, "norm", "http://127.0.0.1:9/v1", "sk-norm").await;

    let updated = voice::update_settings(
        State(state.clone()),
        identity(&user),
        Json(voice::UpdateVoiceSettingsInput {
            stt_model: Some("whisper-1".to_owned()),
            tts_model: Some("qwen3-tts-flash".to_owned()),
            tts_voice: Some("Cherry".to_owned()),
            router_model: Some("gpt-5-mini".to_owned()),
            router_reasoning_effort: Some("low".to_owned()),
            presence_mode: Some("shared".to_owned()),
            wake_words: Some(vec!["Cybion".to_owned(), "总控".to_owned()]),
            input_mode: Some("ptt".to_owned()),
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
    assert_eq!(updated.input_mode, "ptt");
    assert_eq!(updated.wake_words, vec!["Cybion", "总控"]);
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

    let invalid = voice::update_settings(
        State(state.clone()),
        identity(&user),
        Json(voice::UpdateVoiceSettingsInput {
            stt_model: None,
            tts_model: None,
            tts_voice: None,
            router_model: None,
            router_reasoning_effort: Some("ultra".to_owned()),
            presence_mode: None,
            wake_words: None,
            input_mode: None,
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

    // Update effort to "low"
    let _ = voice::update_settings(
        State(state.clone()),
        identity(&user),
        Json(voice::UpdateVoiceSettingsInput {
            stt_model: None,
            tts_model: None,
            tts_voice: None,
            router_model: None,
            router_reasoning_effort: Some("low".to_owned()),
            presence_mode: None,
            wake_words: None,
            input_mode: None,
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
