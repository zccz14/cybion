use super::tests::{insert_upstream, test_state};
use super::*;
use ed25519_dalek::{Signer, SigningKey};

pub(super) fn base64url(bytes: &[u8]) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut encoded = String::new();
    let mut buffer = 0_u32;
    let mut bits = 0;
    for byte in bytes {
        buffer = (buffer << 8) | u32::from(*byte);
        bits += 8;
        while bits >= 6 {
            bits -= 6;
            encoded.push(ALPHABET[((buffer >> bits) & 63) as usize] as char);
        }
    }
    if bits > 0 {
        encoded.push(ALPHABET[((buffer << (6 - bits)) & 63) as usize] as char);
    }
    encoded
}

async fn install_test_issuer(
    state: &AppState,
) -> (String, SigningKey, tokio::task::JoinHandle<()>) {
    let key = SigningKey::from_bytes(&[42; 32]);
    let jwks = json!({"keys":[{
        "kid":"test","kty":"OKP","crv":"Ed25519","alg":"EdDSA","use":"sig",
        "x":base64url(&key.verifying_key().to_bytes()),
    }]});
    let issuer_listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let issuer = format!("http://{}", issuer_listener.local_addr().unwrap());
    let issuer_task = tokio::spawn(async move {
        axum::serve(
            issuer_listener,
            Router::new().route("/jwks", get(move || async { Json(jwks) })),
        )
        .await
        .unwrap();
    });
    let layer = AuthMiniLayer::from_issuer(&issuer, AUTH_AUDIENCE, JwksCachePolicy::default())
        .await
        .unwrap();
    assert!(state.auth.set(layer).is_ok());
    (issuer, key, issuer_task)
}

fn browser_token(issuer: &str, key: &SigningKey, subject: &str, session: &str) -> String {
    let claims = json!({
        "sub":subject,"sid":session,"iss":issuer,"aud":AUTH_AUDIENCE,
        "amr":["webauthn"],"typ":"access","iat":now(),"exp":now()+60,
    });
    let signing_input = format!(
        "{}.{}",
        base64url(br#"{"alg":"EdDSA","kid":"test"}"#),
        base64url(claims.to_string().as_bytes())
    );
    format!(
        "{signing_input}.{}",
        base64url(&key.sign(signing_input.as_bytes()).to_bytes())
    )
}

#[tokio::test]
async fn authenticated_http_settings_round_trip_drives_thread_creation() {
    let (_root, state) = test_state();
    let (issuer, key, issuer_task) = install_test_issuer(&state).await;
    let token = browser_token(&issuer, &key, "http-settings-owner", "test-session");
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    assert!(admin_user_sync(&state.admin_db_path, "http-settings-owner", true).unwrap());
    // The account's endpoint is now a row only the settings page writes; seed it
    // the way the Norm switch would so the rest of the round trip stays the same.
    let owner = user_for_subject(&state, "http-settings-owner").unwrap();
    crate::cloud::tests::insert_upstream_with_key(
        &state,
        &owner,
        "http fixture",
        "http://127.0.0.1:9/v1",
        "sk-http-fixture",
    )
    .await;
    let other_owner = user_for_subject(&state, "http-settings-other").unwrap();
    crate::cloud::tests::insert_upstream(&state, &other_owner, "other", "http://127.0.0.1:9/v1")
        .await;
    let server = tokio::spawn(async move { axum::serve(listener, app(state)).await.unwrap() });
    let client = reqwest::Client::new();
    // The endpoint editor and the managed NormAI credential are gone: nothing
    // may re-create an upstream or mint a credential over HTTP.
    for (method, path) in [
        (reqwest::Method::GET, "api/integrations/upstreams"),
        (reqwest::Method::POST, "api/integrations/upstreams"),
        (reqwest::Method::PUT, "api/integrations/upstreams/anything"),
        (
            reqwest::Method::DELETE,
            "api/integrations/upstreams/anything",
        ),
        (reqwest::Method::POST, "api/integrations/normai"),
        (reqwest::Method::POST, "api/integrations/normai/rotate"),
    ] {
        assert_eq!(
            client
                .request(method, format!("{base}/{path}"))
                .bearer_auth(&token)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::NOT_FOUND,
            "{path} must stay deleted"
        );
    }
    let settings_url = format!("{base}/api/thread-defaults");
    let defaults = json!({"model":"gpt-6-astra","reasoning_effort":"max","service_tier_fast":true,"context_budget_tokens":150000,"minimal_mode":false,"image_generation_model":"gpt-image-2","audio_transcription_model":null,"search_model":null,"max_loaded_manuals":12,"initial_manual_ids":[],"budget_usd_nanos":0});
    for method in [reqwest::Method::GET, reqwest::Method::PUT] {
        assert_eq!(
            client
                .request(method, &settings_url)
                .json(&defaults)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::UNAUTHORIZED
        );
    }
    let saved: Value = client
        .put(&settings_url)
        .bearer_auth(&token)
        .json(&defaults)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(saved, defaults);
    let loaded: Value = client
        .get(&settings_url)
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(loaded, defaults);
    assert_eq!(
        client
            .put(&settings_url)
            .bearer_auth(&token)
            .json(&json!({"model":"gpt-6-astra"}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
    let created: Value = client
        .post(format!("{base}/api/threads"))
        .bearer_auth(&token)
        .json(&json!({"title":"HTTP smoke"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    // `upstream_id` is not compared: the endpoint is the account's, so a new
    // Thread carries no id of its own.
    for field in ["model", "reasoning_effort", "service_tier_fast"] {
        assert_eq!(created[field], defaults[field]);
    }
    let thread_url = format!("{base}/api/threads/{}", created["id"].as_str().unwrap());
    let patched: Value = client
        .patch(&thread_url)
        .bearer_auth(&token)
        .json(&json!({"service_tier_fast":false}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(patched["service_tier_fast"], false);
    assert_eq!(
        client
            .patch(&thread_url)
            .bearer_auth(&token)
            .json(&json!({"web_search":true}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNPROCESSABLE_ENTITY
    );
    assert_eq!(
        client
            .patch(&thread_url)
            .bearer_auth(&token)
            .json(&json!({}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::BAD_REQUEST
    );
    let experiments_url = format!("{base}/api/experimental-features");
    let initial: Value = client
        .get(&experiments_url)
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        initial,
        json!({"thread_id_header":false,"session_id_header":false})
    );
    for (update, expected) in [
        (
            json!({"session_id_header":true}),
            json!({"thread_id_header":false,"session_id_header":true}),
        ),
        (
            json!({"thread_id_header":true}),
            json!({"thread_id_header":true,"session_id_header":true}),
        ),
        (
            json!({"session_id_header":false}),
            json!({"thread_id_header":true,"session_id_header":false}),
        ),
    ] {
        let saved: Value = client
            .put(&experiments_url)
            .bearer_auth(&token)
            .json(&update)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(saved, expected);
        let loaded: Value = client
            .get(&experiments_url)
            .bearer_auth(&token)
            .send()
            .await
            .unwrap()
            .error_for_status()
            .unwrap()
            .json()
            .await
            .unwrap();
        assert_eq!(loaded, expected);
    }
    assert_eq!(
        client
            .put(&experiments_url)
            .json(&json!({"session_id_header":true}))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    let other_token = browser_token(&issuer, &key, "http-settings-other", "other-session");
    let gated = json!({"thread_id_header":false,"session_id_header":true});
    for method in [reqwest::Method::GET, reqwest::Method::PUT] {
        assert_eq!(
            client
                .request(method, &experiments_url)
                .json(&gated)
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::UNAUTHORIZED
        );
    }
    assert_eq!(
        client
            .put(&experiments_url)
            .bearer_auth(&other_token)
            .json(&gated)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::FORBIDDEN
    );
    let unchanged_features: Value = client
        .get(&experiments_url)
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(
        unchanged_features,
        json!({"thread_id_header":true,"session_id_header":false})
    );
    let other_defaults = json!({"model":"gpt-6-astra","reasoning_effort":"max","service_tier_fast":true,"context_budget_tokens":150000});
    assert_eq!(
        client
            .put(&settings_url)
            .bearer_auth(&other_token)
            .json(&other_defaults)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::OK
    );
    server.abort();
    issuer_task.abort();
}

fn browser_identity_for(user: &User) -> axum::Extension<Caller> {
    axum::Extension(Caller {
        user: user.clone(),
        credential: Credential::Session {
            bearer: String::new(),
        },
    })
}

async fn read_request_head(stream: &mut tokio::net::TcpStream) -> String {
    use tokio::io::AsyncReadExt;
    let mut bytes = Vec::new();
    let mut buffer = [0_u8; 4096];
    loop {
        let read = stream.read(&mut buffer).await.unwrap();
        assert_ne!(read, 0);
        bytes.extend_from_slice(&buffer[..read]);
        if bytes.windows(4).any(|window| window == b"\r\n\r\n") {
            return String::from_utf8(bytes).unwrap();
        }
    }
}

async fn serve_model_catalog_once() -> (u16, tokio::task::JoinHandle<String>) {
    use tokio::io::AsyncWriteExt;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let task = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let head = read_request_head(&mut socket).await;
        let body = json!({"object":"list","data":[{"id":"gpt-5.6-terra"},{"id":"meta-llama/Llama-3.1-8B-Instruct"}]}).to_string();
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
        head
    });
    (port, task)
}

#[tokio::test]
async fn authenticated_http_models_route_serves_the_endpoint_catalog() {
    let (_root, state) = test_state();
    let (issuer, key, issuer_task) = install_test_issuer(&state).await;
    let token = browser_token(&issuer, &key, "http-models-owner", "models-session");
    let (catalog_port, catalog) = serve_model_catalog_once().await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let owner = user_for_subject(&state, "http-models-owner").unwrap();
    let _created = crate::cloud::tests::insert_upstream_with_key(
        &state,
        &owner,
        "catalog",
        &format!("http://127.0.0.1:{catalog_port}/v1"),
        "sk-http-models",
    )
    .await;
    let server = tokio::spawn(async move { axum::serve(listener, app(state)).await.unwrap() });
    let client = reqwest::Client::new();
    let models: Value = client
        .get(format!("{base}/api/integrations/upstreams/models"))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let upstreams = models["upstreams"].as_array().unwrap();
    assert_eq!(upstreams.len(), 1);
    // The catalog names the endpoint by its host: there is one per account and
    // no id of any kind to hand out.
    assert_eq!(upstreams[0]["name"], "127.0.0.1");
    assert!(upstreams[0].get("id").is_none());
    assert_eq!(
        upstreams[0]["models"],
        json!(["gpt-5.6-terra", "meta-llama/Llama-3.1-8B-Instruct"])
    );
    assert!(upstreams[0]["error"].is_null());
    assert_eq!(
        client
            .get(format!("{base}/api/integrations/upstreams/models"))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    catalog.await.unwrap();
    server.abort();
    issuer_task.abort();
}

#[tokio::test]
async fn available_models_come_from_each_configured_endpoint_catalog() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "models-owner").unwrap();
    let empty = upstreams::models(
        State(state.clone()),
        browser_identity_for(&user),
        Query(upstreams::ModelsQuery { kind: None }),
    )
    .await
    .unwrap()
    .0;
    assert!(empty.upstreams.is_empty());

    let (catalog_port, catalog) = serve_model_catalog_once().await;
    let created = crate::cloud::tests::insert_upstream_with_key(
        &state,
        &user,
        "custom",
        &format!("http://127.0.0.1:{catalog_port}/v1"),
        "sk-custom",
    )
    .await;
    let models = upstreams::models(
        State(state.clone()),
        browser_identity_for(&user),
        Query(upstreams::ModelsQuery { kind: None }),
    )
    .await
    .unwrap()
    .0;
    assert_eq!(models.upstreams.len(), 1);
    assert_eq!(models.upstreams[0].name, created.name);
    assert_eq!(
        models.upstreams[0].models,
        ["gpt-5.6-terra", "meta-llama/Llama-3.1-8B-Instruct"]
    );
    assert!(models.upstreams[0].error.is_none());
    let head = catalog.await.unwrap().to_lowercase();
    assert!(head.starts_with("get /v1/models http/1.1"));
    assert!(head.contains("authorization: bearer sk-custom"));
    assert!(head.contains("session-id: "));

    let defaults = ThreadDefaults {
        search_model: None,
        budget_usd_nanos: 0,
        audio_transcription_model: None,
        model: "meta-llama/Llama-3.1-8B-Instruct".to_owned(),
        reasoning_effort: "high".to_owned(),
        service_tier_fast: false,
        context_budget_tokens: 150_000,
        minimal_mode: false,
        image_generation_model: String::new(),
        max_loaded_manuals: 12,
        initial_manual_ids: Vec::new(),
    };
    assert_eq!(
        update_thread_defaults(
            State(state),
            browser_identity_for(&user),
            Json(defaults.clone())
        )
        .await
        .unwrap()
        .0,
        defaults
    );
}

/// The audio input picker asks its catalog for `?kind=sst`. A whitelist that
/// only knew `image` answered 400, so every speech-to-text model stayed
/// invisible even on an upstream that served two of them.
#[tokio::test]
async fn the_audio_picker_reads_the_upstream_speech_to_text_catalog() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "audio-models-owner").unwrap();
    let (catalog_port, catalog) = serve_model_catalog_once().await;
    let created = crate::cloud::tests::insert_upstream_with_key(
        &state,
        &user,
        "norm",
        &format!("http://127.0.0.1:{catalog_port}/v1"),
        "sk-audio",
    )
    .await;
    let catalogs = upstreams::models(
        State(state.clone()),
        browser_identity_for(&user),
        Query(upstreams::ModelsQuery {
            kind: Some("sst".to_owned()),
        }),
    )
    .await
    .unwrap()
    .0;
    assert_eq!(catalogs.upstreams.len(), 1);
    assert_eq!(catalogs.upstreams[0].name, created.name);
    assert_eq!(
        catalogs.upstreams[0].models,
        ["gpt-5.6-terra", "meta-llama/Llama-3.1-8B-Instruct"]
    );
    let head = catalog.await.unwrap().to_lowercase();
    assert!(
        head.starts_with("get /v1/models?kind=sst http/1.1"),
        "the speech-to-text kind must reach the upstream catalog: {head}"
    );

    // tts has no feature behind it yet, so the catalog keeps refusing it.
    match upstreams::models(
        State(state.clone()),
        browser_identity_for(&user),
        Query(upstreams::ModelsQuery {
            kind: Some("tts".to_owned()),
        }),
    )
    .await
    {
        Ok(_) => panic!("an unknown kind must not be forwarded"),
        Err(error) => assert_eq!(error.status, StatusCode::BAD_REQUEST),
    }
}

#[tokio::test]
async fn experimental_features_can_only_be_changed_by_the_administrator() {
    let (_root, state) = test_state();
    assert!(admin_user_sync(&state.admin_db_path, "root", true).unwrap());
    let user = user_for_subject(&state, "other-user").unwrap();
    for feature in ["thread_id_header", "session_id_header"] {
        let error = update_experimental_features(
            State(state.clone()),
            browser_identity_for(&user),
            Json(serde_json::from_value(json!({feature:true})).unwrap()),
        )
        .await
        .err()
        .expect("non-administrator must be rejected");
        assert_eq!(error.status, StatusCode::FORBIDDEN);
    }
    let features = experimental_features(State(state)).await.unwrap().0;
    assert!(!features.thread_id_header);
    assert!(!features.session_id_header);
}

#[tokio::test]
async fn thread_defaults_persist_per_user_and_only_apply_to_new_threads() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "defaults-owner").unwrap();
    let other = user_for_subject(&state, "other-owner").unwrap();
    let initial = read_thread_defaults(State(state.clone()), browser_identity_for(&user))
        .await
        .unwrap()
        .0;
    assert_eq!(initial, ThreadDefaults::default());
    insert_upstream(&state, &user, "defaults", "http://127.0.0.1:9/v1").await;
    let old_thread = create_thread(
        State(state.clone()),
        browser_identity_for(&user),
        Json(serde_json::from_value(json!({})).unwrap()),
    )
    .await
    .unwrap()
    .0;
    let defaults = ThreadDefaults {
        search_model: None,
        budget_usd_nanos: 0,
        audio_transcription_model: None,
        model: "gpt-6-astra".to_owned(),
        reasoning_effort: "max".to_owned(),
        service_tier_fast: true,
        context_budget_tokens: 150_000,
        minimal_mode: false,
        image_generation_model: String::new(),
        max_loaded_manuals: 12,
        initial_manual_ids: Vec::new(),
    };
    let saved = update_thread_defaults(
        State(state.clone()),
        browser_identity_for(&user),
        Json(defaults.clone()),
    )
    .await
    .unwrap()
    .0;
    assert_eq!(saved, defaults);
    assert_eq!(
        read_thread_defaults(State(state.clone()), browser_identity_for(&user))
            .await
            .unwrap()
            .0,
        defaults
    );
    assert_eq!(
        read_thread_defaults(State(state.clone()), browser_identity_for(&other))
            .await
            .unwrap()
            .0,
        initial
    );
    let new_thread = create_thread(
        State(state.clone()),
        browser_identity_for(&user),
        Json(serde_json::from_value(json!({"title":"Browser defaults"})).unwrap()),
    )
    .await
    .unwrap()
    .0;
    assert_eq!(new_thread.model, defaults.model);
    assert_eq!(new_thread.reasoning_effort, defaults.reasoning_effort);
    assert!(new_thread.service_tier_fast);
    for model in [None, Some("gpt-5.6-sol")] {
        let thread = create_thread(
            State(state.clone()),
            axum::Extension(Caller {
                user: user.clone(),
                credential: Credential::Key {
                    id: "settings-key".to_owned(),
                },
            }),
            Json(CreateThreadInput {
                search_model: None,
                preset: None,
                budget_usd_nanos: None,
                title: None,
                external_ref: None,
                model: model.map(str::to_owned),
                reasoning_effort: None,
                service_tier_fast: None,
                initial_manual_ids: None,
                context_budget_tokens: None,
                minimal_mode: None,
                image_generation_model: None,
                max_loaded_manuals: None,
                audio_transcription_model: None,
            }),
        )
        .await
        .unwrap()
        .0;
        assert_eq!(thread.model, model.unwrap_or(&defaults.model));
        assert_eq!(thread.reasoning_effort, "max");
        assert!(thread.service_tier_fast);
    }
    let old_thread = read_thread_for(&state, &user, old_thread.id).await.unwrap();
    assert_eq!(old_thread.model, initial.model);
    assert_eq!(old_thread.reasoning_effort, initial.reasoning_effort);
    assert!(!old_thread.service_tier_fast);
    // `old_thread` keeps whatever id it was created with: nothing resolves
    // through it, because the endpoint belongs to the account.

    let reset = ThreadDefaults {
        search_model: None,
        budget_usd_nanos: 0,
        audio_transcription_model: None,
        model: initial.model.clone(),
        reasoning_effort: initial.reasoning_effort.clone(),
        service_tier_fast: initial.service_tier_fast,
        context_budget_tokens: initial.context_budget_tokens,
        minimal_mode: false,
        image_generation_model: String::new(),
        max_loaded_manuals: 12,
        initial_manual_ids: Vec::new(),
    };
    let _ = update_thread_defaults(
        State(state.clone()),
        browser_identity_for(&user),
        Json(reset),
    )
    .await
    .unwrap();
    let next = create_thread_for(
        &state,
        &user,
        serde_json::from_value(json!({})).unwrap(),
        ThreadOrigin::Web,
    )
    .await
    .unwrap();
    assert_eq!(next.model, initial.model);
    assert_eq!(next.reasoning_effort, initial.reasoning_effort);
    assert!(!next.service_tier_fast);
    let existing = read_thread_for(&state, &user, new_thread.id).await.unwrap();
    assert_eq!(existing.model, defaults.model);
    assert!(existing.service_tier_fast);
    let connection = open_user(&user.path, false).unwrap();
    assert_eq!(
        connection
            .query_row("SELECT COUNT(*) FROM thread_defaults", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        1
    );
}

#[tokio::test]
async fn thread_defaults_reject_invalid_values_without_overwriting_saved_settings() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "validation-owner").unwrap();
    insert_upstream(&state, &user, "validation", "http://127.0.0.1:9/v1").await;
    let saved = ThreadDefaults {
        search_model: None,
        budget_usd_nanos: 0,
        audio_transcription_model: None,
        model: "gpt-6-astra".to_owned(),
        reasoning_effort: "high".to_owned(),
        service_tier_fast: true,
        context_budget_tokens: 150_000,
        minimal_mode: false,
        image_generation_model: String::new(),
        max_loaded_manuals: 12,
        initial_manual_ids: Vec::new(),
    };
    let _ = update_thread_defaults(
        State(state.clone()),
        browser_identity_for(&user),
        Json(saved.clone()),
    )
    .await
    .unwrap();
    for (model, effort) in [
        ("", "high"),
        ("bad model", "high"),
        ("gpt-6-astra", "invalid"),
    ] {
        let error = update_thread_defaults(
            State(state.clone()),
            browser_identity_for(&user),
            Json(ThreadDefaults {
                search_model: None,
                budget_usd_nanos: 0,
                audio_transcription_model: None,
                model: model.to_owned(),
                reasoning_effort: effort.to_owned(),
                service_tier_fast: false,
                context_budget_tokens: 150_000,
                minimal_mode: false,
                image_generation_model: String::new(),
                max_loaded_manuals: 12,
                initial_manual_ids: Vec::new(),
            }),
        )
        .await
        .unwrap_err();
        assert_eq!(error.status, StatusCode::BAD_REQUEST);
    }
    let error = update_thread_defaults(
        State(state.clone()),
        browser_identity_for(&user),
        Json(ThreadDefaults {
            search_model: None,
            budget_usd_nanos: 0,
            audio_transcription_model: None,
            model: "gpt-6-astra".to_owned(),
            reasoning_effort: "high".to_owned(),
            service_tier_fast: false,
            context_budget_tokens: 150_000,
            minimal_mode: false,
            image_generation_model: "not a model".to_owned(),
            max_loaded_manuals: 12,
            initial_manual_ids: Vec::new(),
        }),
    )
    .await
    .unwrap_err();
    assert_eq!(error.status, StatusCode::BAD_REQUEST);
    assert_eq!(
        read_thread_defaults(State(state.clone()), browser_identity_for(&user))
            .await
            .unwrap()
            .0,
        saved
    );
    for input in [
        json!({"model":"gpt-6-astra"}),
        json!({"model":"gpt-6-astra","reasoning_effort":"high","service_tier_fast":"false"}),
        json!({"model":"gpt-6-astra","reasoning_effort":"high","service_tier_fast":false,"user_id":"another-user"}),
        json!({"model":"gpt-6-astra","reasoning_effort":"high","service_tier_fast":false,"web_search":true}),
    ] {
        assert!(serde_json::from_value::<ThreadDefaults>(input).is_err());
    }
    for budget in [-1_i64, MAX_CONTEXT_BUDGET_TOKENS + 1] {
        let error = update_thread_defaults(
            State(state.clone()),
            browser_identity_for(&user),
            Json(ThreadDefaults {
                search_model: None,
                budget_usd_nanos: 0,
                audio_transcription_model: None,
                model: "gpt-6-astra".to_owned(),
                reasoning_effort: "high".to_owned(),
                service_tier_fast: true,
                context_budget_tokens: budget,
                minimal_mode: false,
                image_generation_model: String::new(),
                max_loaded_manuals: 12,
                initial_manual_ids: Vec::new(),
            }),
        )
        .await
        .unwrap_err();
        assert_eq!(error.status, StatusCode::BAD_REQUEST);
    }
    // The cap on loaded Manuals is a request-size bound, so an unset or absurd
    // value is refused at the settings boundary instead of clamped.
    for cap in [0_i64, manual_loads::MAX_CONFIGURED_LOADED_MANUALS + 1] {
        let error = update_thread_defaults(
            State(state.clone()),
            browser_identity_for(&user),
            Json(ThreadDefaults {
                search_model: None,
                budget_usd_nanos: 0,
                audio_transcription_model: None,
                model: "gpt-6-astra".to_owned(),
                reasoning_effort: "high".to_owned(),
                service_tier_fast: true,
                context_budget_tokens: 150_000,
                minimal_mode: false,
                image_generation_model: String::new(),
                max_loaded_manuals: cap,
                initial_manual_ids: Vec::new(),
            }),
        )
        .await
        .unwrap_err();
        assert_eq!(error.status, StatusCode::BAD_REQUEST);
    }
    assert_eq!(
        read_thread_defaults(State(state), browser_identity_for(&user))
            .await
            .unwrap()
            .0,
        saved
    );
}

#[test]
fn legacy_thread_schema_upgrade_keeps_threads_and_defaults() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("existing.sqlite3");
    let connection = Connection::open(&path).unwrap();
    connection
        .execute_batch(
            "CREATE TABLE threads (
                id TEXT PRIMARY KEY, title TEXT NOT NULL, model TEXT NOT NULL,
                reasoning_effort TEXT NOT NULL DEFAULT 'medium' CHECK(reasoning_effort IN ('none','low','medium','high','xhigh','max')),
                service_tier_fast INTEGER NOT NULL DEFAULT 0 CHECK(service_tier_fast IN (0,1)),
                status TEXT NOT NULL CHECK(status IN ('idle','running','failed')),
                created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL
             );
             CREATE TABLE thread_defaults (
                id INTEGER PRIMARY KEY CHECK(id=1),
                model TEXT NOT NULL,
                reasoning_effort TEXT NOT NULL CHECK(reasoning_effort IN ('none','low','medium','high','xhigh','max')),
                service_tier_fast INTEGER NOT NULL CHECK(service_tier_fast IN (0,1))
             );
             PRAGMA user_version=13;
             INSERT INTO threads VALUES('existing-thread','Keep me','gpt-6-astra','high',1,'idle',1,2);
             INSERT INTO thread_defaults VALUES(1,'gpt-6-astra','max',1);",
        )
        .unwrap();
    connection.execute_batch(USER_SCHEMA).unwrap();
    drop(connection);

    for _ in 0..2 {
        let connection = open_user(&path, false).unwrap();
        let thread = load_thread(&connection, "existing-thread").unwrap();
        assert_eq!(thread.title, "Keep me");
        assert_eq!(thread.reasoning_effort, "high");
        assert!(thread.service_tier_fast);
        assert_eq!(thread.minimal_mode, None);
        assert_eq!(thread.archived_at, None);
        assert_eq!(thread.created_by, "web");
        assert_eq!(thread.external_ref, None);
        let api_key_id: Option<String> = connection
            .query_row(
                "SELECT api_key_id FROM threads WHERE id='existing-thread'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(api_key_id, None);
        assert_eq!(
            load_thread_defaults(&connection).unwrap(),
            ThreadDefaults {
                search_model: None,
                budget_usd_nanos: 0,
                audio_transcription_model: None,
                model: "gpt-6-astra".to_owned(),
                reasoning_effort: "max".to_owned(),
                service_tier_fast: true,
                context_budget_tokens: DEFAULT_CONTEXT_BUDGET_TOKENS,
                minimal_mode: false,
                image_generation_model: String::new(),
                max_loaded_manuals: 12,
                initial_manual_ids: Vec::new(),
            }
        );
    }
}

#[test]
fn max_reasoning_upgrade_preserves_existing_history_and_foreign_keys() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("existing.sqlite3");
    let connection = Connection::open(&path).unwrap();
    connection.execute_batch(
        "CREATE TABLE threads (
            id TEXT PRIMARY KEY, title TEXT NOT NULL, model TEXT NOT NULL,
            reasoning_effort TEXT NOT NULL DEFAULT 'medium' CHECK(reasoning_effort IN ('none','low','medium','high','xhigh')),
            service_tier_fast INTEGER NOT NULL DEFAULT 0 CHECK(service_tier_fast IN (0,1)),
            status TEXT NOT NULL CHECK(status IN ('idle','running','failed')),
            created_at INTEGER NOT NULL, updated_at INTEGER NOT NULL
         );
         PRAGMA user_version=7;",
    ).unwrap();
    connection
        .execute_batch(schema_tests::LEGACY_HISTORY_SCHEMA)
        .unwrap();
    connection.execute_batch(USER_SCHEMA).unwrap();
    connection.execute_batch(
        "DROP TABLE thread_defaults;
         INSERT INTO threads VALUES('existing-thread','Keep me','gpt-6-astra','high',1,'running',1,2);
         INSERT INTO history_records(id,thread_id,role,content,kind,payload,created_at) VALUES(11,'existing-thread','user','Keep my history','input','{\"role\":\"user\",\"content\":\"Keep my history\"}',1);
         INSERT INTO workers(id,label,token_hash,created_at) VALUES('worker-1','Worker','worker-hash',1);
         INSERT INTO api_keys(id,label,prefix,secret_hash,created_at) VALUES('key-1','Key','prefix','key-hash',1);
         INSERT INTO worker_calls(id,worker_id,thread_id,input_record_id,name,arguments_json,status,created_at) VALUES('call-1','worker-1','existing-thread',11,'bash','{}','queued',1);
         INSERT INTO reasoning_audits(id,input_record_id,thread_id,model,status,started_at) VALUES(21,11,'existing-thread','gpt-6-astra','in_flight',1);
         INSERT INTO response_states(audit_id,snapshot) VALUES(21,'{}');",
    ).unwrap();
    drop(connection);

    for _ in 0..2 {
        let connection = open_user(&path, false).unwrap();
        let thread = load_thread(&connection, "existing-thread").unwrap();
        assert_eq!(thread.title, "Keep me");
        assert_eq!(thread.status, "running");
        assert_eq!(thread.reasoning_effort, "high");
        assert!(thread.service_tier_fast);
        for table in [
            "threads",
            "history_records",
            "workers",
            "api_keys",
            "worker_calls",
            "reasoning_audits",
            "response_states",
        ] {
            let count: i64 = connection
                .query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |row| {
                    row.get(0)
                })
                .unwrap();
            assert_eq!(count, 1, "lost rows in {table}");
        }
        let payload: String = connection
            .query_row(
                "SELECT payload FROM history_records WHERE id=11",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(payload, r#"{"role":"user","content":"Keep my history"}"#);
        assert_eq!(
            load_thread_defaults(&connection).unwrap(),
            ThreadDefaults::default()
        );
        assert_eq!(
            connection
                .query_row("PRAGMA foreign_keys", [], |row| row.get::<_, i64>(0))
                .unwrap(),
            1
        );
    }
    let connection = open_user(&path, false).unwrap();
    for effort in ["none", "low", "medium", "high", "xhigh", "max"] {
        connection
            .execute(
                "UPDATE threads SET reasoning_effort=? WHERE id='existing-thread'",
                [effort],
            )
            .unwrap();
        assert_eq!(
            load_thread(&connection, "existing-thread")
                .unwrap()
                .reasoning_effort,
            effort
        );
    }
    assert!(connection.execute("INSERT INTO history_records(thread_id,kind,payload,created_at) VALUES('missing-thread','input','{}',1)", []).is_err());
    connection
        .execute("DELETE FROM threads WHERE id='existing-thread'", [])
        .unwrap();
    assert_eq!(
        connection
            .query_row("SELECT COUNT(*) FROM history_records", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
    assert_eq!(
        connection
            .query_row("SELECT COUNT(*) FROM response_states", [], |row| row
                .get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[tokio::test]
async fn minimal_mode_round_trips_at_both_configuration_levels() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "minimal-mode-owner").unwrap();
    insert_upstream(&state, &user, "minimal", "http://127.0.0.1:9/v1").await;
    let thread = create_thread_for(
        &state,
        &user,
        serde_json::from_value(json!({})).unwrap(),
        ThreadOrigin::Web,
    )
    .await
    .unwrap();
    assert_eq!(thread.minimal_mode, None);
    for (override_value, expected) in [
        (Some(true), Some(true)),
        (None, None),
        (Some(false), Some(false)),
    ] {
        let patched = update_thread(
            State(state.clone()),
            browser_identity_for(&user),
            AxumPath(thread.id.clone()),
            Json(UpdateThreadInput {
                search_model: None,
                budget_usd_nanos: None,
                audio_transcription_model: None,
                title: None,
                model: None,
                reasoning_effort: None,
                service_tier_fast: None,
                context_budget_tokens: None,
                minimal_mode: Some(override_value),
                image_generation_model: None,
                max_loaded_manuals: None,
                archived: None,
                initial_manual_ids: None,
            }),
        )
        .await
        .unwrap()
        .0;
        assert_eq!(patched.minimal_mode, expected);
    }
    let defaults = ThreadDefaults {
        search_model: None,
        budget_usd_nanos: 0,
        audio_transcription_model: None,
        model: "gpt-6-astra".to_owned(),
        reasoning_effort: "high".to_owned(),
        service_tier_fast: false,
        context_budget_tokens: 150_000,
        minimal_mode: true,
        image_generation_model: String::new(),
        max_loaded_manuals: 12,
        initial_manual_ids: Vec::new(),
    };
    let saved = update_thread_defaults(
        State(state.clone()),
        browser_identity_for(&user),
        Json(defaults.clone()),
    )
    .await
    .unwrap()
    .0;
    assert!(saved.minimal_mode);
    assert_eq!(
        read_thread_defaults(State(state), browser_identity_for(&user))
            .await
            .unwrap()
            .0,
        defaults
    );
}

#[tokio::test]
async fn image_generation_model_round_trips_at_both_configuration_levels() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "image-model-owner").unwrap();
    insert_upstream(&state, &user, "image-model", "http://127.0.0.1:9/v1").await;
    let thread = create_thread_for(
        &state,
        &user,
        serde_json::from_value(json!({})).unwrap(),
        ThreadOrigin::Web,
    )
    .await
    .unwrap();
    // Both levels start empty: image generation is disabled until a model is
    // chosen, and an unset Thread override follows the account default.
    assert_eq!(thread.image_generation_model, None);
    assert_eq!(
        read_thread_defaults(State(state.clone()), browser_identity_for(&user))
            .await
            .unwrap()
            .0
            .image_generation_model,
        ""
    );
    for (override_value, expected) in [
        (
            Some(Some("gpt-image-2".to_owned())),
            Some("gpt-image-2".to_owned()),
        ),
        (Some(Some(String::new())), Some(String::new())),
        (Some(None), None),
    ] {
        let patched = update_thread(
            State(state.clone()),
            browser_identity_for(&user),
            AxumPath(thread.id.clone()),
            Json(UpdateThreadInput {
                search_model: None,
                budget_usd_nanos: None,
                audio_transcription_model: None,
                title: None,
                model: None,
                reasoning_effort: None,
                service_tier_fast: None,
                context_budget_tokens: None,
                minimal_mode: None,
                image_generation_model: override_value,
                max_loaded_manuals: None,
                archived: None,
                initial_manual_ids: None,
            }),
        )
        .await
        .unwrap()
        .0;
        assert_eq!(patched.image_generation_model, expected);
    }
    let error = update_thread(
        State(state.clone()),
        browser_identity_for(&user),
        AxumPath(thread.id.clone()),
        Json(UpdateThreadInput {
            search_model: None,
            budget_usd_nanos: None,
            audio_transcription_model: None,
            title: None,
            model: None,
            reasoning_effort: None,
            service_tier_fast: None,
            context_budget_tokens: None,
            minimal_mode: None,
            image_generation_model: Some(Some("not a model".to_owned())),
            max_loaded_manuals: None,
            archived: None,
            initial_manual_ids: None,
        }),
    )
    .await
    .unwrap_err();
    assert_eq!(error.status, StatusCode::BAD_REQUEST);
    let defaults = ThreadDefaults {
        search_model: None,
        budget_usd_nanos: 0,
        audio_transcription_model: None,
        model: "gpt-6-astra".to_owned(),
        reasoning_effort: "high".to_owned(),
        service_tier_fast: false,
        context_budget_tokens: 150_000,
        minimal_mode: false,
        image_generation_model: "gpt-image-2".to_owned(),
        max_loaded_manuals: 12,
        initial_manual_ids: Vec::new(),
    };
    let saved = update_thread_defaults(
        State(state.clone()),
        browser_identity_for(&user),
        Json(defaults.clone()),
    )
    .await
    .unwrap()
    .0;
    assert_eq!(saved.image_generation_model, "gpt-image-2");
    assert_eq!(
        read_thread_defaults(State(state), browser_identity_for(&user))
            .await
            .unwrap()
            .0,
        defaults
    );
}

#[tokio::test]
async fn max_loaded_manuals_round_trips_at_both_configuration_levels() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "loaded-cap-owner").unwrap();
    insert_upstream(&state, &user, "loaded-cap", "http://127.0.0.1:9/v1").await;
    let thread = create_thread_for(
        &state,
        &user,
        serde_json::from_value(json!({})).unwrap(),
        ThreadOrigin::Web,
    )
    .await
    .unwrap();
    // Both levels start at the built-in cap: twelve, not the old eight.
    assert_eq!(thread.max_loaded_manuals, None);
    assert_eq!(
        read_thread_defaults(State(state.clone()), browser_identity_for(&user))
            .await
            .unwrap()
            .0
            .max_loaded_manuals,
        manual_loads::DEFAULT_MAX_LOADED_MANUALS
    );
    assert_eq!(manual_loads::DEFAULT_MAX_LOADED_MANUALS, 12);
    for (override_value, expected) in [(Some(Some(3_i64)), Some(3)), (Some(None), None)] {
        let patched = update_thread(
            State(state.clone()),
            browser_identity_for(&user),
            AxumPath(thread.id.clone()),
            Json(UpdateThreadInput {
                search_model: None,
                budget_usd_nanos: None,
                audio_transcription_model: None,
                title: None,
                model: None,
                reasoning_effort: None,
                service_tier_fast: None,
                context_budget_tokens: None,
                minimal_mode: None,
                image_generation_model: None,
                max_loaded_manuals: override_value,
                archived: None,
                initial_manual_ids: None,
            }),
        )
        .await
        .unwrap()
        .0;
        assert_eq!(patched.max_loaded_manuals, expected);
    }
    for cap in [0_i64, manual_loads::MAX_CONFIGURED_LOADED_MANUALS + 1] {
        let error = update_thread(
            State(state.clone()),
            browser_identity_for(&user),
            AxumPath(thread.id.clone()),
            Json(UpdateThreadInput {
                search_model: None,
                budget_usd_nanos: None,
                audio_transcription_model: None,
                title: None,
                model: None,
                reasoning_effort: None,
                service_tier_fast: None,
                context_budget_tokens: None,
                minimal_mode: None,
                image_generation_model: None,
                max_loaded_manuals: Some(Some(cap)),
                archived: None,
                initial_manual_ids: None,
            }),
        )
        .await
        .unwrap_err();
        assert_eq!(error.status, StatusCode::BAD_REQUEST);
    }
    let defaults = ThreadDefaults {
        search_model: None,
        budget_usd_nanos: 0,
        audio_transcription_model: None,
        model: "gpt-6-astra".to_owned(),
        reasoning_effort: "high".to_owned(),
        service_tier_fast: false,
        context_budget_tokens: 150_000,
        minimal_mode: false,
        image_generation_model: String::new(),
        max_loaded_manuals: 20,
        initial_manual_ids: Vec::new(),
    };
    let saved = update_thread_defaults(
        State(state.clone()),
        browser_identity_for(&user),
        Json(defaults.clone()),
    )
    .await
    .unwrap()
    .0;
    assert_eq!(saved.max_loaded_manuals, 20);
    assert_eq!(
        read_thread_defaults(State(state), browser_identity_for(&user))
            .await
            .unwrap()
            .0,
        defaults
    );
}

#[tokio::test]
async fn creating_a_thread_pins_the_same_settings_the_panel_edits() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "create-settings-owner").unwrap();
    insert_upstream(&state, &user, "create-settings", "http://127.0.0.1:9/v1").await;
    // Omitted: every setting follows the account default, exactly like a Thread
    // that never set an override.
    let plain = create_thread_for(
        &state,
        &user,
        serde_json::from_value(json!({})).unwrap(),
        ThreadOrigin::Web,
    )
    .await
    .unwrap();
    assert_eq!(plain.context_budget_tokens, None);
    assert_eq!(plain.minimal_mode, None);
    assert_eq!(plain.image_generation_model, None);
    assert_eq!(plain.max_loaded_manuals, None);
    assert_eq!(plain.audio_transcription_model, None);

    // Named at creation: the first message carries what the panel showed, and
    // the Thread reads them back.
    let pinned = create_thread_for(
        &state,
        &user,
        serde_json::from_value(json!({
            "context_budget_tokens": 150000,
            "minimal_mode": true,
            "image_generation_model": "gpt-image-2",
            "max_loaded_manuals": 4,
            "audio_transcription_model": "whisper-1",
        }))
        .unwrap(),
        ThreadOrigin::Web,
    )
    .await
    .unwrap();
    assert_eq!(pinned.context_budget_tokens, Some(150_000));
    assert_eq!(pinned.minimal_mode, Some(true));
    assert_eq!(
        pinned.image_generation_model.as_deref(),
        Some("gpt-image-2")
    );
    assert_eq!(pinned.max_loaded_manuals, Some(4));
    assert_eq!(
        pinned.audio_transcription_model.as_deref(),
        Some("whisper-1")
    );
    let read = read_thread_for(&state, &user, thread_id(&pinned.id).unwrap())
        .await
        .unwrap();
    assert_eq!(read.context_budget_tokens, Some(150_000));
    assert_eq!(read.minimal_mode, Some(true));
    assert_eq!(read.image_generation_model.as_deref(), Some("gpt-image-2"));
    assert_eq!(read.max_loaded_manuals, Some(4));
    assert_eq!(read.audio_transcription_model.as_deref(), Some("whisper-1"));
}

#[tokio::test]
async fn a_thread_keeps_its_own_speech_to_text_model() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "stt-override-owner").unwrap();
    insert_upstream(&state, &user, "stt", "http://127.0.0.1:9/v1").await;
    let thread = create_thread_for(
        &state,
        &user,
        serde_json::from_value(json!({})).unwrap(),
        ThreadOrigin::Web,
    )
    .await
    .unwrap();
    // The account default names one model; the Thread names another.
    user_db(&state, &user, true, {
        let defaults = ThreadDefaults {
            budget_usd_nanos: 0,
            audio_transcription_model: Some("account-default-stt".to_owned()),
            ..ThreadDefaults::default()
        };
        move |connection| {
            connection.execute(
                "INSERT INTO thread_defaults(id,model,reasoning_effort,service_tier_fast,context_budget_tokens,minimal_mode,image_generation_model,max_loaded_manuals,audio_transcription_model) VALUES(1,'test-model','medium',0,200000,0,'',12,?)
                 ON CONFLICT(id) DO UPDATE SET audio_transcription_model=excluded.audio_transcription_model",
                params![defaults.audio_transcription_model],
            )?;
            Ok(())
        }
    })
    .await
    .unwrap();
    let patched = update_thread(
        State(state.clone()),
        browser_identity_for(&user),
        AxumPath(thread.id.clone()),
        Json(serde_json::from_value(json!({"audio_transcription_model": "thread-stt"})).unwrap()),
    )
    .await
    .unwrap()
    .0;
    assert_eq!(
        patched.audio_transcription_model.as_deref(),
        Some("thread-stt")
    );
    let read = read_thread_for(&state, &user, thread_id(&thread.id).unwrap())
        .await
        .unwrap();
    assert_eq!(
        read.audio_transcription_model.as_deref(),
        Some("thread-stt")
    );
    // And the Thread's own choice is what a transcription would run with.
    let defaults = user_db(&state, &user, false, |connection| {
        load_thread_defaults(connection)
    })
    .await
    .unwrap();
    assert_eq!(
        effective_audio_transcription_model(Some(&read), &defaults).as_deref(),
        Some("thread-stt")
    );
}

/// A preset is a named snapshot: a Thread started from it runs on exactly what
/// the preset held, and keeps only the name — editing or deleting the preset
/// afterwards never reaches back into that Thread.
#[tokio::test]
async fn a_thread_started_from_a_preset_runs_on_what_the_preset_held() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "preset-owner").unwrap();
    insert_upstream(&state, &user, "presets", "http://127.0.0.1:9/v1").await;
    let settings = ThreadDefaults {
        search_model: None,
        budget_usd_nanos: 2_000_000_000,
        audio_transcription_model: None,
        model: "gpt-6-astra".to_owned(),
        reasoning_effort: "max".to_owned(),
        service_tier_fast: true,
        context_budget_tokens: 150_000,
        minimal_mode: false,
        image_generation_model: String::new(),
        max_loaded_manuals: 8,
        initial_manual_ids: Vec::new(),
    };
    let saved = update_thread_preset(
        State(state.clone()),
        browser_identity_for(&user),
        AxumPath("researcher".to_owned()),
        Json(ThreadPresetInput {
            name: None,
            use_when: "需要跨源取证且要最强推理时".to_owned(),
            settings: settings.clone(),
        }),
    )
    .await
    .unwrap()
    .0;
    assert_eq!(saved.name, "researcher");
    assert_eq!(saved.use_when, "需要跨源取证且要最强推理时");
    assert_eq!(saved.settings, settings);
    assert_eq!(saved.thread_count, 0);

    // The account default stays untouched: a preset is a second source, not a
    // rewrite of the first.
    assert_eq!(
        read_thread_defaults(State(state.clone()), browser_identity_for(&user))
            .await
            .unwrap()
            .0,
        ThreadDefaults::default()
    );

    let thread = create_thread(
        State(state.clone()),
        browser_identity_for(&user),
        Json(serde_json::from_value(json!({"preset": "researcher"})).unwrap()),
    )
    .await
    .unwrap()
    .0;
    assert_eq!(thread.model, "gpt-6-astra");
    assert_eq!(thread.reasoning_effort, "max");
    assert!(thread.service_tier_fast);
    assert_eq!(thread.budget_usd_nanos, Some(2_000_000_000));
    assert_eq!(thread.max_loaded_manuals, Some(8));

    // The Thread kept the name, which is what the list counts.
    let recorded: Option<String> = user_db(&state, &user, false, move |connection| {
        Ok(connection
            .query_row(
                "SELECT preset_name FROM threads WHERE id=?1",
                [&thread.id],
                |row| row.get(0),
            )
            .unwrap())
    })
    .await
    .unwrap();
    assert_eq!(recorded.as_deref(), Some("researcher"));
    let listed = list_thread_presets(State(state.clone()), browser_identity_for(&user))
        .await
        .unwrap()
        .0;
    // 取单里排在最前的是内置的账户默认，后面才是这条具名预设。
    assert_eq!(listed.len(), 2);
    assert_eq!(listed[0].name, "default");
    assert!(listed[0].builtin);
    assert_eq!(listed[1].thread_count, 1);

    // A name the account does not have is a mistake, and the error says which
    // names it does have: that list is how a caller discovers real presets.
    let missing = create_thread(
        State(state.clone()),
        browser_identity_for(&user),
        Json(serde_json::from_value(json!({"preset": "nobody"})).unwrap()),
    )
    .await
    .unwrap_err();
    assert!(missing.message.contains("available: researcher"));

    let bad_name = update_thread_preset(
        State(state.clone()),
        browser_identity_for(&user),
        AxumPath("not a slug".to_owned()),
        Json(ThreadPresetInput {
            name: None,
            use_when: "随便".to_owned(),
            settings,
        }),
    )
    .await
    .unwrap_err();
    assert!(bad_name.message.contains("preset name must be"));

    let deleted = delete_thread_preset(
        State(state.clone()),
        browser_identity_for(&user),
        AxumPath("researcher".to_owned()),
    )
    .await
    .unwrap()
    .0;
    assert_eq!(deleted, json!({ "deleted": true }));
    // 删掉具名预设之后，取单里只剩内置的账户默认那一条。
    let listed = list_thread_presets(State(state), browser_identity_for(&user))
        .await
        .unwrap()
        .0;
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].name, "default");
}

/// A user database written before presets shipped sits at schema 62: it has
/// neither the `thread_presets` table nor `threads.preset_name`. Opening it
/// used to stamp the version to 63 without ever running `USER_SCHEMA`, so the
/// table stayed missing for every account that upgraded — the list endpoint
/// then failed with `no such table: thread_presets` although a brand-new
/// database, which runs `USER_SCHEMA` at creation, listed presets fine.
#[tokio::test]
async fn a_schema_62_database_gains_the_preset_table_when_it_upgrades() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "preset-upgrade-owner").unwrap();
    user_db(&state, &user, true, move |connection| {
        // Exactly what the 62 -> 63 upgrade adds, removed again: nothing else
        // changed in the schema between 0.6.115 and this version.
        connection.execute_batch(
            "DROP TABLE thread_presets;
             ALTER TABLE threads DROP COLUMN preset_name;
             PRAGMA user_version=62;",
        )?;
        let missing: i64 = connection.query_row(
            "SELECT COUNT(*) FROM sqlite_schema WHERE type='table' AND name='thread_presets'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(missing, 0);
        ensure_user_schema(connection)?;
        assert_eq!(
            connection.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))?,
            USER_SCHEMA_VERSION
        );
        let present: i64 = connection.query_row(
            "SELECT COUNT(*) FROM sqlite_schema WHERE type='table' AND name='thread_presets'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(present, 1);
        let column: i64 = connection.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('threads') WHERE name='preset_name'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(column, 1);
        Ok(())
    })
    .await
    .unwrap();
    // The endpoint an upgraded account actually calls: an empty list, not an
    // internal error. This is the regression the upgrade missed.
    let listed = list_thread_presets(State(state), browser_identity_for(&user))
        .await
        .unwrap()
        .0;
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].name, "default");
}

/// The databases 0.6.116 already stamped are the ones that must also heal: they
/// report schema 63 but never ran the DDL, so the repair cannot wait for a
/// database still at 62. Schema 64 exists to catch exactly these.
#[tokio::test]
async fn a_database_stamped_63_without_the_preset_table_is_repaired() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "preset-stamped-63-owner").unwrap();
    user_db(&state, &user, true, move |connection| {
        connection.execute_batch(
            "DROP TABLE thread_presets;
             PRAGMA user_version=63;",
        )?;
        ensure_user_schema(connection)?;
        assert_eq!(
            connection.query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))?,
            USER_SCHEMA_VERSION
        );
        let present: i64 = connection.query_row(
            "SELECT COUNT(*) FROM sqlite_schema WHERE type='table' AND name='thread_presets'",
            [],
            |row| row.get(0),
        )?;
        assert_eq!(present, 1);
        Ok(())
    })
    .await
    .unwrap();
    // 删掉具名预设之后，取单里只剩内置的账户默认那一条。
    let listed = list_thread_presets(State(state), browser_identity_for(&user))
        .await
        .unwrap()
        .0;
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].name, "default");
}

/// A rename moves the label carried by the Threads that recorded it — and nothing
/// else. The count must survive, and the Thread must still run on what it was
/// created with.
#[tokio::test]
async fn renaming_a_preset_moves_the_label_and_leaves_the_thread_alone() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "rename-owner").unwrap();
    insert_upstream(&state, &user, "rename", "http://127.0.0.1:9/v1").await;
    let settings = ThreadDefaults {
        model: "gpt-6-astra".to_owned(),
        reasoning_effort: "max".to_owned(),
        ..ThreadDefaults::default()
    };
    let create = |name: &str, use_when: &str| ThreadPresetInput {
        name: Some(name.to_owned()),
        use_when: use_when.to_owned(),
        settings: settings.clone(),
    };
    let _ = update_thread_preset(
        State(state.clone()),
        browser_identity_for(&user),
        AxumPath("researcher".to_owned()),
        Json(create("researcher", "需要读多份手册时")),
    )
    .await
    .unwrap();
    let thread = create_thread(
        State(state.clone()),
        browser_identity_for(&user),
        Json(serde_json::from_value(json!({"preset": "researcher"})).unwrap()),
    )
    .await
    .unwrap()
    .0;
    let renamed = update_thread_preset(
        State(state.clone()),
        browser_identity_for(&user),
        AxumPath("researcher".to_owned()),
        Json(create("quant_researcher", "需要读多份手册且要最强推理时")),
    )
    .await
    .unwrap()
    .0;
    assert_eq!(renamed.name, "quant_researcher");
    assert_eq!(renamed.use_when, "需要读多份手册且要最强推理时");
    assert_eq!(renamed.thread_count, 1, "the count follows the rename");
    let (label, model, effort): (Option<String>, String, String) =
        user_db(&state, &user, false, move |connection| {
            Ok(connection.query_row(
                "SELECT preset_name,model,reasoning_effort FROM threads WHERE id=?1",
                [&thread.id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            )?)
        })
        .await
        .unwrap();
    assert_eq!(label.as_deref(), Some("quant_researcher"));
    assert_eq!(model, "gpt-6-astra");
    assert_eq!(effort, "max");
}

/// 搜索是一个型号：旧写法（`deepseek` / `openai`）归一，别的名字在这里就被拒，
/// 没点名时跟随账户默认，都没有就落到 DeepSeek。
#[test]
fn search_model_normalizes_legacy_values_and_falls_back_to_deepseek() {
    assert_eq!(
        search_model("deepseek".to_owned()).unwrap(),
        "deepseek-search"
    );
    assert_eq!(search_model("openai".to_owned()).unwrap(), "openai-search");
    assert_eq!(
        search_model("deepseek-search".to_owned()).unwrap(),
        "deepseek-search"
    );
    assert!(search_model("qwen".to_owned()).is_err());

    let defaults = ThreadDefaults::default();
    assert_eq!(effective_search_model(None, &defaults), "deepseek-search");
    let configured = ThreadDefaults {
        search_model: Some("openai".to_owned()),
        ..defaults
    };
    assert_eq!(effective_search_model(None, &configured), "openai-search");
}

/// 改名之前存下来的预置（`search_source` 那一版）必须还能读：`ThreadDefaults` 是
/// `deny_unknown_fields` 的，少一个别名，所有老预置都会变成「unreadable」500。
#[test]
fn presets_saved_before_the_rename_still_decode() {
    let legacy = r#"{
        "model":"deepseek-flash","reasoning_effort":"medium","service_tier_fast":false,
        "context_budget_tokens":200000,"minimal_mode":false,"image_generation_model":"",
        "max_loaded_manuals":12,"initial_manual_ids":[],"audio_transcription_model":null,
        "search_source":"openai","budget_usd_nanos":0
    }"#;
    let decoded: ThreadDefaults = serde_json::from_str(legacy).expect("老预置要能读出来");
    assert_eq!(decoded.search_model.as_deref(), Some("openai"));
    assert_eq!(
        effective_search_model(
            None,
            &ThreadDefaults {
                search_model: decoded.search_model,
                ..ThreadDefaults::default()
            }
        ),
        "openai-search"
    );

    // 改名之后写进去的 key 同样是新名字，两个方向都不含糊。
    let current = serde_json::to_string(&ThreadDefaults::default()).unwrap();
    assert!(current.contains("\"search_model\""));
    assert!(!current.contains("\"search_source\""));
}

/// 线上真实形状：预置是端点并入模型名之前存的，`upstream_id` 今天已经不在结构体
/// 里。读侧得把它当历史忽略——一条旧预置不该让整张预设列表变成 500。
#[test]
fn presets_saved_with_a_dropped_field_still_decode() {
    let legacy = r#"{"model":"gpt-6.2-astra","upstream_id":"01a0fc24-2f21-7671-bdbe-8e071d8be2a1","reasoning_effort":"max","service_tier_fast":false,"context_budget_tokens":400000,"minimal_mode":false,"image_generation_model":"gpt-image-2.5-sunburst","max_loaded_manuals":12,"initial_manual_ids":["2b7b2b90-00a7-4c92-8b10-bee31b246e3a"],"audio_transcription_model":"qwen-audio-3.0-asr-flash","budget_usd_nanos":0}"#;
    let decoded = decode_stored_defaults(legacy).expect("带已经删掉的键也要读得出来");
    assert_eq!(decoded.model, "gpt-6.2-astra");
    assert_eq!(decoded.reasoning_effort, "max");
    assert_eq!(decoded.context_budget_tokens, 400_000);
    assert_eq!(decoded.image_generation_model, "gpt-image-2.5-sunburst");
    assert_eq!(
        decoded.initial_manual_ids,
        vec!["2b7b2b90-00a7-4c92-8b10-bee31b246e3a"]
    );
    assert_eq!(
        decoded.audio_transcription_model.as_deref(),
        Some("qwen-audio-3.0-asr-flash")
    );
    // 写回去只有今天的字段：用户改一次，库里的老键就跟着消退。
    let rewritten = serde_json::to_string(&decoded).unwrap();
    assert!(!rewritten.contains("upstream_id"));

    // 严格留给写入侧：请求里拼错的字段仍然是错，不是被悄悄丢掉。
    assert!(serde_json::from_str::<ThreadDefaults>(legacy).is_err());

    // 改过名的旧键仍旧说话：忽略的是删掉的字段，不是旧名字。
    let renamed = r#"{"model":"deepseek-flash","search_source":"openai","reasoning_effort":"medium","service_tier_fast":false,"audio_transcription_model":null}"#;
    assert_eq!(
        decode_stored_defaults(renamed)
            .unwrap()
            .search_model
            .as_deref(),
        Some("openai")
    );
}

/// 列表读的是整张表，所以一条旧行就够打挂整页。这条用例把库里的形状按老版本写好，
/// 再走一遍页面走的那条路：取单要成功，且那条旧预置的设置原样还在。
#[tokio::test]
async fn a_preset_saved_before_a_field_was_dropped_still_lists() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "legacy-preset-owner").unwrap();
    let legacy = r#"{"model":"gpt-6.2-astra","upstream_id":"01a0fc24-2f21-7671-bdbe-8e071d8be2a1","reasoning_effort":"max","service_tier_fast":false,"context_budget_tokens":400000,"minimal_mode":false,"image_generation_model":"gpt-image-2.5-sunburst","max_loaded_manuals":12,"initial_manual_ids":[],"audio_transcription_model":null,"budget_usd_nanos":0}"#;
    user_db(&state, &user, true, move |connection| {
        connection.execute(
            "INSERT INTO thread_presets(name,settings,use_when,created_at,updated_at) VALUES(?1,?2,?3,?4,?4)",
            params!["researcher", legacy, "需要外部资料检索时", now()],
        )?;
        Ok(())
    })
    .await
    .unwrap();

    let listed = list_thread_presets(State(state.clone()), browser_identity_for(&user))
        .await
        .expect("一条旧预置不该让预设列表读不到")
        .0;
    // 内置那条排最前，旧预置照它保存的样子列出来。
    assert_eq!(listed[0].name, "default");
    assert!(listed[0].builtin);
    let researcher = listed
        .iter()
        .find(|preset| preset.name == "researcher")
        .unwrap();
    assert_eq!(researcher.use_when, "需要外部资料检索时");
    assert_eq!(researcher.settings.model, "gpt-6.2-astra");
    assert_eq!(researcher.settings.reasoning_effort, "max");
    assert_eq!(researcher.settings.context_budget_tokens, 400_000);
    assert!(!researcher.builtin);
}

/// 预设与账户默认共走 `validate_thread_defaults`：保存 `search_model` 不能被静默置空，
/// 旧写法（`openai` / `deepseek`）要归一，非法值要直接拒掉，以此预设起线程时要带到线程行上。
#[tokio::test]
async fn thread_presets_and_defaults_persist_and_validate_search_model() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "preset-search-model-owner").unwrap();
    insert_upstream(&state, &user, "presets", "http://127.0.0.1:9/v1").await;

    // 具名预设保存搜索模型（包括旧写法归一）后，读回来仍然是该型号。
    let saved = update_thread_preset(
        State(state.clone()),
        browser_identity_for(&user),
        AxumPath("researcher".to_owned()),
        Json(ThreadPresetInput {
            name: None,
            use_when: "需要调用 OpenAI 搜索核查资料时".to_owned(),
            settings: ThreadDefaults {
                search_model: Some("openai".to_owned()),
                ..ThreadDefaults::default()
            },
        }),
    )
    .await
    .unwrap()
    .0;
    assert_eq!(
        saved.settings.search_model.as_deref(),
        Some("openai-search")
    );

    let listed = list_thread_presets(State(state.clone()), browser_identity_for(&user))
        .await
        .unwrap()
        .0;
    let researcher = listed
        .iter()
        .find(|preset| preset.name == "researcher")
        .unwrap();
    assert_eq!(
        researcher.settings.search_model.as_deref(),
        Some("openai-search")
    );

    // 以该预设创建的线程应直接钉住预设里的搜索模型。
    let thread = create_thread(
        State(state.clone()),
        browser_identity_for(&user),
        Json(serde_json::from_value(json!({"preset": "researcher"})).unwrap()),
    )
    .await
    .unwrap()
    .0;
    assert_eq!(thread.search_model.as_deref(), Some("openai-search"));

    // 通过内置 `default` 预设修改账户默认的搜索模型，同样要持久化并可从 `/api/thread-defaults` 读回。
    let default_saved = update_thread_preset(
        State(state.clone()),
        browser_identity_for(&user),
        AxumPath("default".to_owned()),
        Json(ThreadPresetInput {
            name: None,
            use_when: "The account default: every Thread that names no preset starts here."
                .to_owned(),
            settings: ThreadDefaults {
                search_model: Some("openai-search".to_owned()),
                ..ThreadDefaults::default()
            },
        }),
    )
    .await
    .unwrap()
    .0;
    assert_eq!(
        default_saved.settings.search_model.as_deref(),
        Some("openai-search")
    );
    let defaults = read_thread_defaults(State(state.clone()), browser_identity_for(&user))
        .await
        .unwrap()
        .0;
    assert_eq!(defaults.search_model.as_deref(), Some("openai-search"));

    // 直接调 `PUT /api/thread-defaults` 切回 deepseek-search 同样生效。
    let updated_defaults = update_thread_defaults(
        State(state.clone()),
        browser_identity_for(&user),
        Json(ThreadDefaults {
            search_model: Some("deepseek-search".to_owned()),
            ..ThreadDefaults::default()
        }),
    )
    .await
    .unwrap()
    .0;
    assert_eq!(
        updated_defaults.search_model.as_deref(),
        Some("deepseek-search")
    );

    // 不认识的搜索模型直接 400 拒绝，不能静默存成空。
    let rejected = update_thread_preset(
        State(state.clone()),
        browser_identity_for(&user),
        AxumPath("researcher".to_owned()),
        Json(ThreadPresetInput {
            name: None,
            use_when: "非法搜索模型测试".to_owned(),
            settings: ThreadDefaults {
                search_model: Some("qwen".to_owned()),
                ..ThreadDefaults::default()
            },
        }),
    )
    .await
    .unwrap_err();
    assert!(rejected.message.contains("invalid search model"));
}
