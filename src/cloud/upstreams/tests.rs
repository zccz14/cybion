use super::*;
use crate::cloud::tests::{insert_upstream, insert_upstream_with_key, test_state};

fn identity(user: &User) -> axum::Extension<Caller> {
    axum::Extension(Caller {
        user: user.clone(),
        credential: Credential::Session {
            bearer: String::new(),
        },
    })
}

#[test]
fn schema_16_materializes_the_legacy_single_configuration_and_binds_threads() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("legacy.sqlite3");
    let connection = Connection::open(&path).unwrap();
    connection
        .execute_batch(
            "CREATE TABLE integration_settings (
                id INTEGER PRIMARY KEY,
                openai_consumer_id TEXT NOT NULL,
                openai_consumer_secret TEXT NOT NULL,
                api_key TEXT NOT NULL,
                openai_base_url TEXT NOT NULL,
                user_agent TEXT NOT NULL,
                originator TEXT NOT NULL,
                linkit_bot_id TEXT NOT NULL,
                linkit_bot_token TEXT NOT NULL,
                linkit_username TEXT NOT NULL,
                updated_at INTEGER NOT NULL
             );
             INSERT INTO integration_settings VALUES
               (1,'','consumer-secret','sk-legacy','https://api.example.com/v1','','','','','',1),
               (1,'','consumer-secret','sk-legacy','https://api.example.com/v1','','','','','',1)
             ON CONFLICT(id) DO NOTHING;
             CREATE TABLE threads (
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
             PRAGMA user_version=15;
             INSERT INTO threads VALUES('legacy-thread','Keep me','gpt-6-astra','high',1,'idle',1,2);
             INSERT INTO thread_defaults VALUES(1,'gpt-6-astra','max',1);",
        )
        .unwrap();
    drop(connection);

    for _ in 0..2 {
        let connection = open_user(&path, false).unwrap();
        let upstream = load_all(&connection).unwrap();
        assert_eq!(upstream.len(), 1);
        assert_eq!(upstream[0].name, "api.example.com");
        assert_eq!(upstream[0].base_url, "https://api.example.com/v1");
        // The explicit key wins over the stored consumer secret.
        assert_eq!(upstream[0].api_key, "sk-legacy");
        assert_eq!(
            connection
                .query_row(
                    "SELECT upstream_id FROM threads WHERE id='legacy-thread'",
                    [],
                    |row| row.get::<_, Option<String>>(0),
                )
                .unwrap()
                .as_deref(),
            Some(upstream[0].id.as_str())
        );
        assert_eq!(
            load_thread_defaults(&connection).unwrap().upstream_id,
            Some(upstream[0].id.clone())
        );
        check_user_foreign_keys(&connection).unwrap();
    }

    // A database without legacy credentials materializes nothing.
    let empty = tempfile::tempdir().unwrap();
    let path = empty.path().join("fresh.sqlite3");
    let connection = open_user(&path, true).unwrap();
    assert!(load_all(&connection).unwrap().is_empty());
}

#[test]
fn schema_16_materializes_a_consumer_only_configuration() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("consumer.sqlite3");
    let connection = Connection::open(&path).unwrap();
    connection
        .execute_batch(
            "CREATE TABLE integration_settings (
                id INTEGER PRIMARY KEY,
                openai_consumer_id TEXT NOT NULL,
                openai_consumer_secret TEXT NOT NULL,
                api_key TEXT NOT NULL,
                openai_base_url TEXT NOT NULL,
                user_agent TEXT NOT NULL,
                originator TEXT NOT NULL,
                linkit_bot_id TEXT NOT NULL,
                linkit_bot_token TEXT NOT NULL,
                linkit_username TEXT NOT NULL,
                updated_at INTEGER NOT NULL
             );
             INSERT INTO integration_settings VALUES
               (1,'consumer-id','sk-consumer','','https://openai.ntnl.io/v1','','','','','',1);
             PRAGMA user_version=15;",
        )
        .unwrap();
    drop(connection);

    let connection = open_user(&path, false).unwrap();
    let upstream = load_all(&connection).unwrap();
    assert_eq!(upstream.len(), 1);
    assert_eq!(upstream[0].name, "openai.ntnl.io");
    assert_eq!(upstream[0].api_key, "sk-consumer");
}

#[tokio::test]
async fn creating_threads_requires_an_existing_upstream() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "upstream-owner").unwrap();

    let unconfigured = create_thread_for(
        &state,
        &user,
        serde_json::from_value(json!({})).unwrap(),
        ThreadOrigin::Web,
    )
    .await
    .unwrap_err();
    assert_eq!(unconfigured.status, StatusCode::CONFLICT);

    let unknown = create_thread_for(
        &state,
        &user,
        serde_json::from_value(json!({"upstream_id":"00000000-0000-4000-8000-000000000001"}))
            .unwrap(),
        ThreadOrigin::Web,
    )
    .await
    .unwrap_err();
    assert_eq!(unknown.status, StatusCode::NOT_FOUND);

    let upstream = insert_upstream(&state, &user, "fixture", "http://127.0.0.1:9/v1").await;
    let explicit = create_thread_for(
        &state,
        &user,
        serde_json::from_value(json!({"upstream_id": upstream.id})).unwrap(),
        ThreadOrigin::Web,
    )
    .await
    .unwrap();
    assert_eq!(explicit.upstream_id.as_deref(), Some(upstream.id.as_str()));

    let through_defaults = update_thread_defaults(
        State(state.clone()),
        identity(&user),
        Json(ThreadDefaults {
            search_source: None,
            budget_usd_nanos: 0,
            audio_transcription_model: None,
            model: "gpt-6-astra".to_owned(),
            upstream_id: Some(upstream.id.clone()),
            reasoning_effort: "medium".to_owned(),
            service_tier_fast: false,
            context_budget_tokens: 200_000,
            minimal_mode: false,
            image_generation_model: String::new(),
            max_loaded_manuals: 12,
            initial_manual_ids: Vec::new(),
        }),
    )
    .await
    .unwrap();
    assert_eq!(
        through_defaults.0.upstream_id.as_deref(),
        Some(upstream.id.as_str())
    );
    let inherited = create_thread_for(
        &state,
        &user,
        serde_json::from_value(json!({})).unwrap(),
        ThreadOrigin::Web,
    )
    .await
    .unwrap();
    assert_eq!(inherited.upstream_id.as_deref(), Some(upstream.id.as_str()));
}

#[tokio::test]
async fn model_catalogs_fetch_every_upstream_and_isolate_failures() {
    use tokio::io::AsyncReadExt;

    let (_root, state) = test_state();
    let user = user_for_subject(&state, "catalog-owner").unwrap();
    assert!(
        super::models(
            State(state.clone()),
            identity(&user),
            Query(ModelsQuery { kind: None }),
        )
        .await
        .unwrap()
        .0
        .upstreams
        .is_empty()
    );

    let good = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let good_port = good.local_addr().unwrap().port();
    let good_task = tokio::spawn(async move {
        let (mut socket, _) = good.accept().await.unwrap();
        let mut bytes = Vec::new();
        let mut buffer = [0_u8; 4096];
        let head = loop {
            let read = socket.read(&mut buffer).await.unwrap();
            assert_ne!(read, 0);
            bytes.extend_from_slice(&buffer[..read]);
            if let Some(end) = bytes.windows(4).position(|window| window == b"\r\n\r\n") {
                break String::from_utf8(bytes[..end].to_vec()).unwrap();
            }
        };
        assert!(head.starts_with("GET /v1/models "));
        assert!(
            head.to_lowercase()
                .contains("authorization: bearer sk-good")
        );
        assert!(head.to_lowercase().contains("session-id: "));
        let body = json!({"object":"list","data":[{"id":"gpt-6-astra"},{"id":"deepseek-flash"}]})
            .to_string();
        use tokio::io::AsyncWriteExt;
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
    });
    let bad = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let bad_port = bad.local_addr().unwrap().port();
    let bad_task = tokio::spawn(async move {
        let (mut socket, _) = bad.accept().await.unwrap();
        use tokio::io::{AsyncReadExt as _, AsyncWriteExt};
        let mut buffer = [0_u8; 4096];
        let _ = socket.read(&mut buffer).await.unwrap();
        let body = json!({"error":{"message":"fixture outage"}}).to_string();
        socket
            .write_all(
                format!(
                    "HTTP/1.1 503 Service Unavailable\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .as_bytes(),
            )
            .await
            .unwrap();
    });

    let healthy = insert_upstream_with_key(
        &state,
        &user,
        "healthy",
        &format!("http://127.0.0.1:{good_port}/v1"),
        "sk-good",
    )
    .await;
    let broken = insert_upstream_with_key(
        &state,
        &user,
        "broken",
        &format!("http://127.0.0.1:{bad_port}/v1"),
        "sk-bad",
    )
    .await;

    let catalogs = super::models(
        State(state),
        identity(&user),
        Query(ModelsQuery { kind: None }),
    )
    .await
    .unwrap()
    .0;
    assert_eq!(catalogs.upstreams.len(), 2);
    let healthy_catalog = catalogs
        .upstreams
        .iter()
        .find(|entry| entry.id == healthy.id)
        .unwrap();
    assert_eq!(healthy_catalog.models, ["gpt-6-astra", "deepseek-flash"]);
    assert!(healthy_catalog.error.is_none());
    let broken_catalog = catalogs
        .upstreams
        .iter()
        .find(|entry| entry.id == broken.id)
        .unwrap();
    assert!(broken_catalog.models.is_empty());
    let error = broken_catalog.error.as_deref().unwrap();
    assert!(error.contains("503"), "{error}");
    good_task.await.unwrap();
    bad_task.await.unwrap();
}

#[tokio::test]
async fn image_model_catalogs_fetch_kind_image_and_reject_unknown_kinds() {
    use tokio::io::AsyncReadExt;

    let (_root, state) = test_state();
    let user = user_for_subject(&state, "image-catalog-owner").unwrap();

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let port = listener.local_addr().unwrap().port();
    let task = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let mut bytes = Vec::new();
        let mut buffer = [0_u8; 4096];
        let head = loop {
            let read = socket.read(&mut buffer).await.unwrap();
            assert_ne!(read, 0);
            bytes.extend_from_slice(&buffer[..read]);
            if let Some(end) = bytes.windows(4).position(|window| window == b"\r\n\r\n") {
                break String::from_utf8(bytes[..end].to_vec()).unwrap();
            }
        };
        // The gateway routes /images/generations by model name over its image
        // catalog, so the controller asks the catalog for exactly that list.
        assert!(head.starts_with("GET /v1/models?kind=image "), "{head}");
        let body = json!({"object":"list","data":[{"id":"gpt-image-2"}]}).to_string();
        use tokio::io::AsyncWriteExt;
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
    });

    let images = insert_upstream_with_key(
        &state,
        &user,
        "images",
        &format!("http://127.0.0.1:{port}/v1"),
        "sk-image",
    )
    .await;

    let catalogs = super::models(
        State(state.clone()),
        identity(&user),
        Query(ModelsQuery {
            kind: Some("image".to_owned()),
        }),
    )
    .await
    .unwrap()
    .0;
    assert_eq!(catalogs.upstreams.len(), 1);
    assert_eq!(catalogs.upstreams[0].id, images.id);
    assert_eq!(catalogs.upstreams[0].models, ["gpt-image-2"]);
    assert!(catalogs.upstreams[0].error.is_none());
    task.await.unwrap();

    // A kind the controller does not know is rejected before any fetch.
    let error = super::models(
        State(state),
        identity(&user),
        Query(ModelsQuery {
            kind: Some("audio".to_owned()),
        }),
    )
    .await
    .unwrap_err();
    assert_eq!(error.status, StatusCode::BAD_REQUEST);
}
