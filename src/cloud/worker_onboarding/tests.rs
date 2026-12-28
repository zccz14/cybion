use super::*;
use crate::cloud::tests::test_state;

fn identity(state: &AppState, name: &str) -> Caller {
    Caller {
        user: user_for_subject(state, name).unwrap(),
        credential: Credential::Session {
            bearer: String::new(),
        },
    }
}
async fn begin(state: &AppState) -> Value {
    start(
        State(state.clone()),
        Json(StartInput {
            device_secret: "a".repeat(64),
            token_hash: hash_secret("device-token"),
            hostname: "Fixture Mac".into(),
            platform: "macos / aarch64".into(),
            version: "0.1.4".into(),
        }),
    )
    .await
    .unwrap()
    .0
}
fn headers(secret: &str) -> HeaderMap {
    let mut headers = HeaderMap::new();
    headers.insert(
        header::AUTHORIZATION,
        format!("Bearer {secret}").parse().unwrap(),
    );
    headers
}

#[tokio::test]
async fn pairing_requires_explicit_approval_and_device_proof_and_never_returns_token() {
    let (_root, state) = test_state();
    let started = begin(&state).await;
    let code = started["user_code"].as_str().unwrap().to_owned();
    let id = started["id"].as_str().unwrap().to_owned();
    let owner = identity(&state, "alice");
    let initial = poll(
        State(state.clone()),
        AxumPath(id.clone()),
        headers(&"a".repeat(64)),
    )
    .await
    .unwrap()
    .0;
    assert_eq!(initial["status"], "pending");
    assert!(initial["user_id"].is_null());
    assert!(
        poll(
            State(state.clone()),
            AxumPath(id.clone()),
            headers(&"b".repeat(64))
        )
        .await
        .is_err()
    );
    let approved = approve(
        State(state.clone()),
        axum::Extension(owner.clone()),
        AxumPath(code.clone()),
        Json(ApproveInput {
            label: "My Mac".into(),
        }),
    )
    .await
    .unwrap()
    .0;
    assert_eq!(approved.status, "approved");
    let again = approve(
        State(state.clone()),
        axum::Extension(owner.clone()),
        AxumPath(code.clone()),
        Json(ApproveInput {
            label: "duplicate".into(),
        }),
    )
    .await
    .unwrap()
    .0;
    assert_eq!(again.worker_id, approved.worker_id);
    assert!(
        read(
            State(state.clone()),
            axum::Extension(identity(&state, "bob")),
            AxumPath(code.clone())
        )
        .await
        .is_err()
    );
    assert!(
        approve(
            State(state.clone()),
            axum::Extension(identity(&state, "bob")),
            AxumPath(code.clone()),
            Json(ApproveInput {
                label: "stolen".into()
            })
        )
        .await
        .is_err()
    );
    let worker = approved.worker_id.clone();
    let id_copy = id.clone();
    pairing_db(&state, move |c| {
        c.execute(
            "UPDATE device_pairings SET last_polled_at=0 WHERE id=?",
            [id_copy],
        )?;
        Ok(())
    })
    .await
    .unwrap();
    let reply = poll(State(state.clone()), AxumPath(id), headers(&"a".repeat(64)))
        .await
        .unwrap()
        .0;
    assert_eq!(reply["status"], "approved");
    assert_eq!(reply["user_id"], "alice");
    assert!(!reply.to_string().contains("device-token"));
    assert!(reply.get("access_token").is_none());
    worker_identity(
        &state,
        &headers("device-token"),
        "alice".into(),
        worker.clone(),
    )
    .await
    .unwrap();
    let worker_copy = worker.clone();
    let count = user_db(&state, &owner.user, false, move |c| {
        let count: i64 = c.query_row("SELECT count(*) FROM workers", [], |r| r.get(0))?;
        c.execute("DELETE FROM workers WHERE id=?", [worker_copy])?;
        Ok(count)
    })
    .await
    .unwrap();
    assert_eq!(count, 1);
    let _ = approve(
        State(state.clone()),
        axum::Extension(owner),
        AxumPath(code),
        Json(ApproveInput {
            label: "must not resurrect".into(),
        }),
    )
    .await
    .unwrap();
    assert!(
        worker_identity(&state, &headers("device-token"), "alice".into(), worker)
            .await
            .is_err()
    );
}

#[tokio::test]
async fn expiry_cancel_and_throttling_are_terminal_and_bounded() {
    let (_root, state) = test_state();
    let started = begin(&state).await;
    let code = started["user_code"].as_str().unwrap().to_owned();
    cancel(
        State(state.clone()),
        axum::Extension(identity(&state, "alice")),
        AxumPath(code.clone()),
    )
    .await
    .unwrap();
    assert!(
        approve(
            State(state.clone()),
            axum::Extension(identity(&state, "alice")),
            AxumPath(code),
            Json(ApproveInput {
                label: "bad".into()
            })
        )
        .await
        .is_err()
    );
    let started = begin(&state).await;
    let code = started["user_code"].as_str().unwrap().to_owned();
    pairing_db(&state, |c| {
        c.execute("UPDATE device_pairings SET expires_at=?", [now() - 1])?;
        Ok(())
    })
    .await
    .unwrap();
    let expired = read(
        State(state.clone()),
        axum::Extension(identity(&state, "alice")),
        AxumPath(code.clone()),
    )
    .await
    .unwrap()
    .0;
    assert_eq!(expired.status, "expired");
    assert!(
        approve(
            State(state.clone()),
            axum::Extension(identity(&state, "alice")),
            AxumPath(code),
            Json(ApproveInput {
                label: "bad".into()
            })
        )
        .await
        .is_err()
    );
    let err = poll(
        State(state.clone()),
        AxumPath(started["id"].as_str().unwrap().to_owned()),
        headers(&"a".repeat(64)),
    )
    .await
    .unwrap_err();
    assert_eq!(err.status, StatusCode::GONE);
    pairing_db(&state, |c| {
        rate_limit(c, "test", 1)?;
        assert_eq!(
            rate_limit(c, "test", 1).unwrap_err().status,
            StatusCode::TOO_MANY_REQUESTS
        );
        Ok(())
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn check_validates_dispatch_and_result_without_creating_a_model_thread() {
    let (_root, state) = test_state();
    let owner = identity(&state, "alice");
    let started = begin(&state).await;
    let paired = approve(
        State(state.clone()),
        axum::Extension(owner.clone()),
        AxumPath(started["user_code"].as_str().unwrap().into()),
        Json(ApproveInput {
            label: "checked".into(),
        }),
    )
    .await
    .unwrap()
    .0;
    let worker = paired.worker_id;
    assert!(
        check_start(
            State(state.clone()),
            axum::Extension(owner.clone()),
            AxumPath(worker.clone())
        )
        .await
        .is_err()
    );
    let id = worker.clone();
    user_db(&state, &owner.user, false, move |c| {
        c.execute("UPDATE workers SET version='0.1.4' WHERE id=?", [id])?;
        Ok(())
    })
    .await
    .unwrap();
    let check = check_start(
        State(state.clone()),
        axum::Extension(owner.clone()),
        AxumPath(worker.clone()),
    )
    .await
    .unwrap()
    .0
    .unwrap();
    let repeated = check_start(
        State(state.clone()),
        axum::Extension(owner.clone()),
        AxumPath(worker.clone()),
    )
    .await
    .unwrap()
    .0
    .unwrap();
    assert_eq!(check.id, repeated.id);
    assert!(
        check_read(
            State(state.clone()),
            axum::Extension(identity(&state, "bob")),
            AxumPath(worker.clone())
        )
        .await
        .is_err()
    );
    let id = worker.clone();
    let call = user_db(&state, &owner.user, false, move |c| {
        claim_worker_call(c, &id)
    })
    .await
    .unwrap()
    .unwrap();
    assert_eq!(call.name, "diagnostics");
    assert_eq!(call.id, check.id);
    let _ = check_received(
        State(state.clone()),
        axum::Extension(owner.user.clone()),
        AxumPath((owner.user.id.clone(), worker.clone(), check.id.clone())),
    )
    .await
    .unwrap();
    let _ = check_received(
        State(state.clone()),
        axum::Extension(owner.user.clone()),
        AxumPath((owner.user.id.clone(), worker.clone(), check.id.clone())),
    )
    .await
    .unwrap();
    assert_eq!(
        check_received(
            State(state.clone()),
            axum::Extension(owner.user.clone()),
            AxumPath((
                owner.user.id.clone(),
                worker.clone(),
                Uuid::new_v4().to_string()
            )),
        )
        .await
        .unwrap_err()
        .status,
        StatusCode::CONFLICT
    );
    let id = worker.clone();
    assert!(
        user_db(&state, &owner.user, false, move |c| claim_worker_call(
            c, &id
        ))
        .await
        .unwrap()
        .is_none()
    );
    let input = serde_json::from_value(
        json!({"result":{"shell":{"status":"ready","detail":"shell_ok"}},"failed":false}),
    )
    .unwrap();
    let _ = check_result(
        State(state.clone()),
        axum::Extension(owner.user.clone()),
        AxumPath((owner.user.id.clone(), worker.clone(), check.id)),
        Json(input),
    )
    .await
    .unwrap();
    let done = check_read(
        State(state.clone()),
        axum::Extension(owner.clone()),
        AxumPath(worker.clone()),
    )
    .await
    .unwrap()
    .0
    .unwrap();
    assert_eq!(done.status, "completed");
    assert!(done.received_at.is_some());
    user_db(&state, &owner.user, false, move |c| {
        let count: i64 = c.query_row("SELECT count(*) FROM threads", [], |r| r.get(0))?;
        assert_eq!(count, 0);
        c.execute(
            "UPDATE worker_checks SET completed_at=NULL,created_at=?",
            [now() - 31],
        )?;
        Ok(())
    })
    .await
    .unwrap();
    assert_eq!(
        check_read(
            State(state.clone()),
            axum::Extension(owner),
            AxumPath(worker)
        )
        .await
        .unwrap()
        .0
        .unwrap()
        .status,
        "timed_out"
    );
}

#[tokio::test]
async fn http_pairing_rejects_unauthenticated_approval_and_keeps_secrets_out_of_public_metadata() {
    let (_root, state) = test_state();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, app(state)).await.unwrap() });
    let client = reqwest::Client::new();
    let reply:Value=client.post(format!("{base}/worker/v1/pairings")).json(&json!({"device_secret":"a".repeat(64),"token_hash":hash_secret("secret"),"hostname":"HTTP device","platform":"linux","version":"0.1.4"})).send().await.unwrap().error_for_status().unwrap().json().await.unwrap();
    assert!(reply.get("device_secret").is_none());
    assert!(reply.get("token_hash").is_none());
    let code = reply["user_code"].as_str().unwrap();
    for method in [
        reqwest::Method::GET,
        reqwest::Method::POST,
        reqwest::Method::DELETE,
    ] {
        assert_eq!(
            client
                .request(method, format!("{base}/api/worker-pairings/{code}"))
                .json(&json!({"label":"no"}))
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::UNAUTHORIZED
        );
    }
    assert_eq!(
        client
            .get(format!(
                "{base}/worker/v1/pairings/{}",
                reply["id"].as_str().unwrap()
            ))
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    let release: Value = client
        .get(format!("{base}/api/worker-release"))
        .send()
        .await
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(release["platforms"].as_array().unwrap().len(), 5);
    server.abort();
}

async fn mock_release_mirror(uri: axum::http::Uri) -> Response {
    let path = uri.path();
    if path == "/v0.2.4/cybion-worker-linux-x86_64.tar.gz" {
        (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/octet-stream")],
            b"archive-bytes".to_vec(),
        )
            .into_response()
    } else if path == "/v0.2.4/cybion-worker-linux-x86_64.tar.gz.sha256" {
        (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "text/plain")],
            b"checksum-text".to_vec(),
        )
            .into_response()
    } else if path == "/v0.2.4/cybion-worker-windows-x86_64.zip" {
        (StatusCode::OK, b"zip-bytes".to_vec()).into_response()
    } else if path == "/v0.2.4/cybion-worker-linux-aarch64.tar.gz" {
        StatusCode::INTERNAL_SERVER_ERROR.into_response()
    } else if path == "/v0.1.7/cybion-worker-android-aarch64.apk" {
        (
            StatusCode::OK,
            [(
                header::CONTENT_TYPE,
                "application/vnd.android.package-archive",
            )],
            b"apk-bytes".to_vec(),
        )
            .into_response()
    } else if path == "/v0.1.7/cybion-worker-android-aarch64.apk.sha256" {
        (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "text/plain")],
            b"apk-checksum".to_vec(),
        )
            .into_response()
    } else {
        StatusCode::NOT_FOUND.into_response()
    }
}

#[tokio::test]
async fn worker_release_downloads_mirror_official_assets_and_validate_requests() {
    let (_root, mut state) = test_state();
    let mirror = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    state.worker_release_base = format!("http://{}", mirror.local_addr().unwrap());
    let mirror_server = tokio::spawn(async move {
        axum::serve(mirror, axum::Router::new().fallback(mock_release_mirror))
            .await
            .unwrap()
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, app(state)).await.unwrap() });
    let client = reqwest::Client::new();

    let response = client
        .get(format!(
            "{base}/worker-release/v0.2.4/cybion-worker-linux-x86_64.tar.gz"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response.headers().get(header::CONTENT_TYPE).unwrap(),
        "application/octet-stream"
    );
    assert_eq!(
        response.headers().get(header::CACHE_CONTROL).unwrap(),
        "public, max-age=3600"
    );
    assert_eq!(
        &response.bytes().await.unwrap()[..],
        "archive-bytes".as_bytes()
    );

    let checksum = client
        .get(format!(
            "{base}/worker-release/v0.2.4/cybion-worker-linux-x86_64.tar.gz.sha256"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(checksum.status(), StatusCode::OK);
    assert_eq!(checksum.text().await.unwrap(), "checksum-text");

    let zip = client
        .get(format!(
            "{base}/worker-release/v0.2.4/cybion-worker-windows-x86_64.zip"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(zip.status(), StatusCode::OK);

    for path in [
        "worker-release/v0.2.4/cybion-worker-linux-x86_64.tar.gz.exe",
        "worker-release/0.2.4/cybion-worker-linux-x86_64.tar.gz",
        "worker-release/v0.2.4.1/cybion-worker-linux-x86_64.tar.gz",
        "worker-release/v0.2.4/cybion-worker-plan9-x86_64.tar.gz",
    ] {
        assert_eq!(
            client
                .get(format!("{base}/{path}"))
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::NOT_FOUND,
            "{path} must be rejected"
        );
    }

    let unpublished = client
        .get(format!(
            "{base}/worker-release/v0.9.9/cybion-worker-linux-x86_64.tar.gz"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(unpublished.status(), StatusCode::NOT_FOUND);

    server.abort();
    mirror_server.abort();
}

#[tokio::test]
async fn worker_release_serves_the_android_apk_from_the_android_mirror() {
    let (_root, mut state) = test_state();
    let mirror = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    state.worker_android_release_base = format!("http://{}", mirror.local_addr().unwrap());
    state.worker_release_base = "http://127.0.0.1:1".to_owned();
    let mirror_server = tokio::spawn(async move {
        axum::serve(mirror, axum::Router::new().fallback(mock_release_mirror))
            .await
            .unwrap()
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, app(state)).await.unwrap() });
    let client = reqwest::Client::new();

    let apk = client
        .get(format!(
            "{base}/worker-release/v0.1.7/cybion-worker-android-aarch64.apk"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(apk.status(), StatusCode::OK);
    assert_eq!(
        apk.headers().get(header::CONTENT_TYPE).unwrap(),
        "application/vnd.android.package-archive"
    );
    assert_eq!(&apk.bytes().await.unwrap()[..], "apk-bytes".as_bytes());

    let checksum = client
        .get(format!(
            "{base}/worker-release/v0.1.7/cybion-worker-android-aarch64.apk.sha256"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(checksum.status(), StatusCode::OK);
    assert_eq!(checksum.text().await.unwrap(), "apk-checksum");

    // The CLI base is unreachable in this fixture, so a desktop asset must
    // fail: proof that the Android asset used the Android upstream base.
    let desktop = client
        .get(format!(
            "{base}/worker-release/v0.2.4/cybion-worker-linux-x86_64.tar.gz"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(desktop.status(), StatusCode::SERVICE_UNAVAILABLE);

    for path in [
        "worker-release/v0.1.7/cybion-worker-android-aarch64.tar.gz",
        "worker-release/v0.1.7/cybion-worker-android-aarch64.apk.zip",
        "worker-release/v0.1.7/cybion-worker-linux-x86_64.apk",
    ] {
        assert_eq!(
            client
                .get(format!("{base}/{path}"))
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::NOT_FOUND,
            "{path} must be rejected"
        );
    }

    server.abort();
    mirror_server.abort();
}

#[tokio::test]
async fn worker_release_downloads_map_mirror_failures_to_unavailable() {
    let (_root, mut state) = test_state();
    let mirror = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    state.worker_release_base = format!("http://{}", mirror.local_addr().unwrap());
    let mirror_server = tokio::spawn(async move {
        axum::serve(mirror, axum::Router::new().fallback(mock_release_mirror))
            .await
            .unwrap()
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, app(state)).await.unwrap() });
    let client = reqwest::Client::new();

    let upstream_error = client
        .get(format!(
            "{base}/worker-release/v0.2.4/cybion-worker-linux-aarch64.tar.gz"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(upstream_error.status(), StatusCode::SERVICE_UNAVAILABLE);

    server.abort();
    mirror_server.abort();

    let (_root, mut state) = test_state();
    state.worker_release_base = "http://127.0.0.1:1".to_owned();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, app(state)).await.unwrap() });
    let unreachable = client
        .get(format!(
            "{base}/worker-release/v0.2.4/cybion-worker-linux-x86_64.tar.gz"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(unreachable.status(), StatusCode::SERVICE_UNAVAILABLE);
    server.abort();
}

#[test]
fn release_download_validation_rejects_junk_paths() {
    assert!(release_version_ok("v0.2.4"));
    assert!(!release_version_ok("0.2.4"));
    assert!(!release_version_ok("v0.2"));
    assert!(!release_version_ok("v0.2.4.1"));
    assert!(!release_version_ok("v0.2.4/../"));
    assert!(!release_version_ok(".."));
    assert!(!release_version_ok("v99999999999999999999.0.0"));
    assert!(release_asset_platform("cybion-worker-linux-x86_64.tar.gz").is_some());
    assert!(release_asset_platform("cybion-worker-linux-x86_64.tar.gz.sha256").is_some());
    assert!(release_asset_platform("cybion-worker-windows-x86_64.zip.sha256").is_some());
    assert!(release_asset_platform("cybion-worker-android-aarch64.apk").is_some());
    assert!(release_asset_platform("cybion-worker-android-aarch64.apk.sha256").is_some());
    assert!(release_asset_platform("../secret").is_none());
    assert!(release_asset_platform("cybion-worker-linux-x86_64.tar.gz.exe").is_none());
    assert!(release_asset_platform("cybion-worker-linux-x86_64.apk").is_none());
    assert!(release_asset_platform("cybion-worker-android-aarch64.tar.gz").is_none());
    assert!(release_asset_platform("cybion-worker-plan9-x86_64.tar.gz").is_none());
}

#[test]
fn code_and_version_validation() {
    assert_eq!(code(" abcd 1234-ef56 ").unwrap(), "ABCD-1234-EF56");
    assert!(code("../../secret").is_err());
    assert!(hex_secret("abcd").is_err());
    assert!(!supports_checks("0.1.3"));
    assert!(supports_checks("0.1.4"));
    assert!(supports_checks("0.2.0"));
    assert!(!supports_checks("garbage"));
    let release: Value =
        serde_json::from_str(include_str!("../../../worker-release.json")).unwrap();
    assert_eq!(release["version"], "v0.5.0");
    assert_eq!(release["platforms"].as_array().unwrap().len(), 5);
    let android = &release["android"];
    let android_version = android["version"].as_str().unwrap();
    assert!(release_version_ok(android_version));
    assert_eq!(
        android["release_url"].as_str().unwrap(),
        format!(
            "https://github.com/zccz14/cybion-worker-for-android/releases/tag/{android_version}"
        )
    );
}

async fn authenticated_fixture(state: &AppState) -> (String, tokio::task::JoinHandle<()>) {
    use crate::cloud::settings_tests::base64url;
    use ed25519_dalek::{Signer, SigningKey};
    let key = SigningKey::from_bytes(&[47; 32]);
    let jwks = json!({"keys":[{"kid":"test","kty":"OKP","crv":"Ed25519","alg":"EdDSA","use":"sig","x":base64url(&key.verifying_key().to_bytes())}]});
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let issuer = format!("http://{}", listener.local_addr().unwrap());
    let task = tokio::spawn(async move {
        axum::serve(
            listener,
            Router::new().route("/jwks", get(move || async { Json(jwks) })),
        )
        .await
        .unwrap()
    });
    let auth = AuthMiniLayer::from_issuer(&issuer, AUTH_AUDIENCE, JwksCachePolicy::default())
        .await
        .unwrap();
    assert!(state.auth.set(auth).is_ok());
    let claims = json!({"sub":"onboarding-http-owner","sid":"fixture","iss":issuer,"aud":AUTH_AUDIENCE,"amr":["webauthn"],"typ":"access","iat":now(),"exp":now()+60});
    let signed = format!(
        "{}.{}",
        base64url(br#"{"alg":"EdDSA","kid":"test"}"#),
        base64url(claims.to_string().as_bytes())
    );
    (
        format!(
            "{signed}.{}",
            base64url(&key.sign(signed.as_bytes()).to_bytes())
        ),
        task,
    )
}

#[tokio::test]
async fn authenticated_http_flow_checks_the_real_event_and_result_routes() {
    let (_root, state) = test_state();
    let (token, issuer) = authenticated_fixture(&state).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, app(state)).await.unwrap() });
    let client = reqwest::Client::new();
    let pairing:Value=client.post(format!("{base}/worker/v1/pairings")).json(&json!({"device_secret":"a".repeat(64),"token_hash":hash_secret("http-worker-token"),"hostname":"HTTP worker","platform":"linux","version":"0.1.4"})).send().await.unwrap().error_for_status().unwrap().json().await.unwrap();
    let approved: PairingView = client
        .post(format!(
            "{base}/api/worker-pairings/{}",
            pairing["user_code"].as_str().unwrap()
        ))
        .bearer_auth(&token)
        .json(&json!({"label":"HTTP test"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let polled: Value = client
        .get(format!(
            "{base}/worker/v1/pairings/{}",
            pairing["id"].as_str().unwrap()
        ))
        .bearer_auth("a".repeat(64))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(polled["status"], "approved");
    let worker_base = format!(
        "{base}/worker/v1/users/onboarding-http-owner/workers/{}",
        approved.worker_id
    );
    client
        .post(format!("{worker_base}/heartbeat"))
        .bearer_auth("http-worker-token")
        .json(&json!({"version":"0.1.4","hostname":"HTTP worker"}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let check: CheckView = client
        .post(format!("{base}/api/workers/{}/check", approved.worker_id))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    let mut events = client
        .get(format!("{worker_base}/events"))
        .bearer_auth("http-worker-token")
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let frame = tokio::time::timeout(Duration::from_secs(5), events.chunk())
        .await
        .unwrap()
        .unwrap()
        .unwrap();
    let frame = String::from_utf8(frame.to_vec()).unwrap();
    assert!(frame.contains("diagnostics"));
    assert!(frame.contains(&check.id));
    drop(events);
    client
        .post(format!("{worker_base}/checks/{}/result", check.id))
        .bearer_auth("http-worker-token")
        .json(&json!({"result":{"shell":{"status":"ready","detail":"shell_ok"}},"failed":false}))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap();
    let done: CheckView = client
        .get(format!("{base}/api/workers/{}/check", approved.worker_id))
        .bearer_auth(&token)
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(done.status, "completed");
    assert_eq!(
        client
            .get(format!("{base}/api/workers/{}/check", approved.worker_id))
            .bearer_auth("http-worker-token")
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    server.abort();
    issuer.abort();
}

#[tokio::test]
async fn simultaneous_approvals_have_one_owner_and_expiring_codes_get_a_claim_window() {
    let (_root, state) = test_state();
    let started = begin(&state).await;
    let code = started["user_code"].as_str().unwrap().to_owned();
    pairing_db(&state, |c| {
        c.execute("UPDATE device_pairings SET expires_at=?", [now() + 2])?;
        Ok(())
    })
    .await
    .unwrap();
    let (first, second) = tokio::join!(
        approve(
            State(state.clone()),
            axum::Extension(identity(&state, "alice")),
            AxumPath(code.clone()),
            Json(ApproveInput {
                label: "Alice device".into()
            })
        ),
        approve(
            State(state.clone()),
            axum::Extension(identity(&state, "bob")),
            AxumPath(code),
            Json(ApproveInput {
                label: "Bob device".into()
            })
        )
    );
    assert_ne!(first.is_ok(), second.is_ok());
    let winner = first.or(second).unwrap().0;
    assert!(winner.expires_at >= now() + 590);
}

// Local-only integration fixture for testing a real Worker binary against the
// real controller routes. Compiled exclusively into the test executable.
#[tokio::test]
#[ignore]
async fn real_worker_fixture() {
    let root = std::env::var("CYBION_ONBOARDING_FIXTURE_DIR").unwrap();
    let (_state_root, state) = test_state();
    let (token, _issuer) = authenticated_fixture(&state).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://localhost:{}", listener.local_addr().unwrap().port());
    let path = PathBuf::from(root).join("fixture.json");
    let content = json!({"base":base,"token":token}).to_string();
    let mut options = fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    use std::io::Write;
    options
        .open(path)
        .unwrap()
        .write_all(content.as_bytes())
        .unwrap();
    axum::serve(listener, app(state)).await.unwrap();
}

#[tokio::test]
async fn revocation_cancels_a_partially_provisioned_reservation_before_retry() {
    let (_root, state) = test_state();
    let owner = identity(&state, "alice");
    let started = begin(&state).await;
    let code = started["user_code"].as_str().unwrap().to_owned();
    let paired = approve(
        State(state.clone()),
        axum::Extension(owner.clone()),
        AxumPath(code.clone()),
        Json(ApproveInput {
            label: "partial".into(),
        }),
    )
    .await
    .unwrap()
    .0;
    // Model a crash between tenant insertion and the final approval update.
    let id = paired.id.clone();
    pairing_db(&state, move |c| {
        c.execute(
            "UPDATE device_pairings SET status='approving' WHERE id=?",
            [id],
        )?;
        Ok(())
    })
    .await
    .unwrap();
    delete_worker(
        State(state.clone()),
        axum::Extension(owner.clone()),
        AxumPath(paired.worker_id.clone()),
    )
    .await
    .unwrap();
    assert!(
        approve(
            State(state.clone()),
            axum::Extension(owner),
            AxumPath(code),
            Json(ApproveInput {
                label: "must not resurrect".into()
            })
        )
        .await
        .is_err()
    );
    assert!(
        worker_identity(
            &state,
            &headers("device-token"),
            "alice".into(),
            paired.worker_id
        )
        .await
        .is_err()
    );
}

async fn mock_exe_release_mirror(uri: axum::http::Uri) -> Response {
    let path = uri.path();
    if path == "/v0.12.1/exe-app-aarch64-apple-darwin.zip" {
        (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/zip")],
            b"exe-app-zip-bytes".to_vec(),
        )
            .into_response()
    } else if path == "/v0.12.1/exe-app-aarch64-apple-darwin.zip.sha256" {
        (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "text/plain")],
            b"exe-app-checksum".to_vec(),
        )
            .into_response()
    } else if path == "/v0.13.0/exe-app-android-aarch64.apk" {
        (
            StatusCode::OK,
            [(
                header::CONTENT_TYPE,
                "application/vnd.android.package-archive",
            )],
            b"exe-android-apk-bytes".to_vec(),
        )
            .into_response()
    } else if path == "/v0.13.0/exe-app-ios-aarch64.ipa" {
        (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/octet-stream")],
            b"exe-ios-ipa-bytes".to_vec(),
        )
            .into_response()
    } else if path == "/v0.12.1/exe-x86_64-unknown-linux-gnu.tar.gz" {
        (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/gzip")],
            b"exe-cli-tar-bytes".to_vec(),
        )
            .into_response()
    } else if path == "/v0.12.1/exe-x86_64-unknown-linux-gnu.bin" {
        (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/octet-stream")],
            b"exe-cli-bin-bytes".to_vec(),
        )
            .into_response()
    } else if path == "/v0.12.1/manifest.json" {
        (
            StatusCode::OK,
            [(header::CONTENT_TYPE, "application/json")],
            br#"{"version":"0.12.1"}"#.to_vec(),
        )
            .into_response()
    } else if path == "/v0.12.1/exe-aarch64-unknown-linux-gnu.tar.gz" {
        StatusCode::INTERNAL_SERVER_ERROR.into_response()
    } else {
        StatusCode::NOT_FOUND.into_response()
    }
}

#[tokio::test]
async fn exe_release_downloads_mirror_official_assets_and_validate_requests() {
    let (_root, mut state) = test_state();
    let mirror = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    state.exe_release_base = format!("http://{}", mirror.local_addr().unwrap());
    let mirror_server = tokio::spawn(async move {
        axum::serve(
            mirror,
            axum::Router::new().fallback(mock_exe_release_mirror),
        )
        .await
        .unwrap()
    });
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(async move { axum::serve(listener, app(state)).await.unwrap() });
    let client = reqwest::Client::new();

    let manifest: Value = client
        .get(format!("{base}/api/exe-release"))
        .send()
        .await
        .unwrap()
        .error_for_status()
        .unwrap()
        .json()
        .await
        .unwrap();
    assert_eq!(manifest["desktop"].as_array().unwrap().len(), 4);
    assert_eq!(manifest["mobile"].as_array().unwrap().len(), 2);
    assert_eq!(manifest["cli"].as_array().unwrap().len(), 5);

    let desktop = client
        .get(format!(
            "{base}/exe-release/v0.12.1/exe-app-aarch64-apple-darwin.zip"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(desktop.status(), StatusCode::OK);
    assert_eq!(
        desktop.headers().get(header::CONTENT_TYPE).unwrap(),
        "application/zip"
    );
    assert_eq!(
        desktop.headers().get(header::CACHE_CONTROL).unwrap(),
        "public, max-age=3600"
    );
    assert_eq!(
        &desktop.bytes().await.unwrap()[..],
        "exe-app-zip-bytes".as_bytes()
    );

    let checksum = client
        .get(format!(
            "{base}/exe-release/v0.12.1/exe-app-aarch64-apple-darwin.zip.sha256"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(checksum.status(), StatusCode::OK);
    assert_eq!(checksum.text().await.unwrap(), "exe-app-checksum");

    let cli_tar = client
        .get(format!(
            "{base}/exe-release/v0.12.1/exe-x86_64-unknown-linux-gnu.tar.gz"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(cli_tar.status(), StatusCode::OK);
    assert_eq!(
        &cli_tar.bytes().await.unwrap()[..],
        "exe-cli-tar-bytes".as_bytes()
    );

    let cli_bin = client
        .get(format!(
            "{base}/exe-release/v0.12.1/exe-x86_64-unknown-linux-gnu.bin"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(cli_bin.status(), StatusCode::OK);
    assert_eq!(
        &cli_bin.bytes().await.unwrap()[..],
        "exe-cli-bin-bytes".as_bytes()
    );

    let signed_manifest = client
        .get(format!("{base}/exe-release/v0.12.1/manifest.json"))
        .send()
        .await
        .unwrap();
    assert_eq!(signed_manifest.status(), StatusCode::OK);

    let android_apk = client
        .get(format!(
            "{base}/exe-release/v0.13.0/exe-app-android-aarch64.apk"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(android_apk.status(), StatusCode::OK);
    assert_eq!(
        &android_apk.bytes().await.unwrap()[..],
        "exe-android-apk-bytes".as_bytes()
    );

    let ios_ipa = client
        .get(format!(
            "{base}/exe-release/v0.13.0/exe-app-ios-aarch64.ipa"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(ios_ipa.status(), StatusCode::OK);
    assert_eq!(
        &ios_ipa.bytes().await.unwrap()[..],
        "exe-ios-ipa-bytes".as_bytes()
    );

    for path in [
        "exe-release/v0.12.1/exe-x86_64-unknown-linux-gnu.tar.gz.exe",
        "exe-release/0.12.1/exe-x86_64-unknown-linux-gnu.tar.gz",
        "exe-release/v0.12.1.1/exe-x86_64-unknown-linux-gnu.tar.gz",
        "exe-release/v0.12.1/exe-plan9-x86_64.tar.gz",
        "exe-release/v0.12.1/exe-app-aarch64-unknown-linux-gnu.tar.gz",
    ] {
        assert_eq!(
            client
                .get(format!("{base}/{path}"))
                .send()
                .await
                .unwrap()
                .status(),
            StatusCode::NOT_FOUND,
            "{path} must be rejected"
        );
    }

    let unpublished = client
        .get(format!(
            "{base}/exe-release/v0.99.9/exe-app-aarch64-apple-darwin.zip"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(unpublished.status(), StatusCode::NOT_FOUND);

    let upstream_error = client
        .get(format!(
            "{base}/exe-release/v0.12.1/exe-aarch64-unknown-linux-gnu.tar.gz"
        ))
        .send()
        .await
        .unwrap();
    assert_eq!(upstream_error.status(), StatusCode::SERVICE_UNAVAILABLE);

    server.abort();
    mirror_server.abort();
}

#[test]
fn exe_release_manifest_and_validation() {
    let manifest: Value = serde_json::from_str(include_str!("../../../exe-release.json")).unwrap();
    let version = manifest["version"].as_str().unwrap();
    assert!(release_version_ok(version));
    assert_eq!(
        manifest["release_url"].as_str().unwrap(),
        format!("https://github.com/zccz14/eXe/releases/tag/{version}")
    );
    let desktop = manifest["desktop"].as_array().unwrap();
    let mobile = manifest["mobile"].as_array().unwrap();
    let cli = manifest["cli"].as_array().unwrap();
    assert_eq!(desktop.len(), 4);
    assert_eq!(mobile.len(), 2);
    assert_eq!(cli.len(), 5);
    for entry in desktop.iter().chain(mobile.iter()).chain(cli.iter()) {
        let asset = entry["asset"].as_str().unwrap();
        assert!(
            exe_release_asset_allowed(asset),
            "manifest asset must be allowlisted: {asset}"
        );
        assert!(
            exe_release_asset_allowed(&format!("{asset}.sha256")),
            "manifest checksum must be allowlisted: {asset}.sha256"
        );
    }
    assert!(exe_release_asset_allowed("install.sh"));
    assert!(exe_release_asset_allowed("install.ps1"));
    assert!(exe_release_asset_allowed("manifest.json"));
    assert!(exe_release_asset_allowed("manifest.json.sig"));
    assert!(!exe_release_asset_allowed("../secret"));
    assert!(!exe_release_asset_allowed(
        "exe-app-aarch64-apple-darwin.tar.gz"
    ));
    assert!(!exe_release_asset_allowed(
        "exe-x86_64-pc-windows-msvc.tar.gz"
    ));
}
