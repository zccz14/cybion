use super::*;
use crate::cloud::tests::{create_test_thread, insert_record, test_state};

async fn fixture() -> (tempfile::TempDir, AppState, User, ThreadView, String, i64) {
    let (root, state) = test_state();
    let user = user_for_subject(&state, "protocol-user").unwrap();
    let thread = create_test_thread(&state, &user).await;
    let worker = Uuid::new_v4().to_string();
    let input=user_db(&state,&user,false,{let worker=worker.clone();let thread=thread.id.clone();move|c|{
        c.execute("UPDATE threads SET status='running' WHERE id=?",[&thread])?;
        c.execute("INSERT INTO workers(id,label,token_hash,status,last_seen_at,created_at,version) VALUES(?,'fixture',?,'online',?,?,'0.2.0')",params![worker,hash_secret("fixture"),now(),now()])?;
        Ok(insert_record(c,&thread,"input",json!({"role":"user","content":"fixture"})))
    }}).await.unwrap();
    (root, state, user, thread, worker, input)
}
async fn queued(
    state: &AppState,
    user: &User,
    thread: &ThreadView,
    worker: &str,
    input: i64,
    provider_id: &str,
) -> String {
    enqueue_worker_call(
        state,
        user,
        worker,
        &thread.id,
        input,
        provider_id.into(),
        "function_call_output".into(),
        "bash".into(),
        json!({"command":"echo once"}),
    )
    .await
    .unwrap()
}

async fn receipt(
    state: &AppState,
    user: &User,
    worker: &str,
    call: &str,
    boot: &str,
) -> Result<Json<Value>, ApiError> {
    let mut headers = HeaderMap::new();
    headers.insert(BOOT_HEADER, boot.parse().unwrap());
    worker_call_received(
        State(state.clone()),
        headers,
        AxumPath((user.id.clone(), worker.to_owned(), call.to_owned())),
        axum::Extension(user.clone()),
    )
    .await
}

#[tokio::test]
async fn receipts_are_idempotent_bound_to_the_delivering_boot_and_suppress_replay() {
    let (_root, state, user, thread, worker, input) = fixture().await;
    let boot = Uuid::new_v4().to_string();
    let call = queued(&state, &user, &thread, &worker, input, "receipt").await;
    user_db(&state, &user, false, {
        let worker = worker.clone();
        let boot = boot.clone();
        let call = call.clone();
        move |c| {
            assert!(register(c, &worker, Some(&boot), Some("0.2.0"))?.is_empty());
            assert_eq!(claim(c, &worker, Some(&boot))?.unwrap().id, call);
            Ok(())
        }
    })
    .await
    .unwrap();
    let _ = receipt(&state, &user, &worker, &call, &boot).await.unwrap();
    let _ = receipt(&state, &user, &worker, &call, &boot).await.unwrap();
    assert_eq!(
        receipt(&state, &user, &worker, &call, &Uuid::new_v4().to_string())
            .await
            .unwrap_err()
            .status,
        StatusCode::CONFLICT
    );
    assert_eq!(
        receipt(&state, &user, &worker, &Uuid::new_v4().to_string(), &boot)
            .await
            .unwrap_err()
            .status,
        StatusCode::CONFLICT
    );
    user_db(&state, &user, false, {
        let worker = worker.clone();
        let boot = boot.clone();
        move |c| {
            let received: Option<i64> = c.query_row(
                "SELECT received_at FROM worker_calls WHERE id=?",
                [&call],
                |r| r.get(0),
            )?;
            assert!(received.is_some());
            assert!(register(c, &worker, Some(&boot), Some("0.2.0"))?.is_empty());
            Ok(())
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn accepted_result_confirms_receipt_without_a_receipt_message() {
    let (_root, state, user, thread, worker, input) = fixture().await;
    let boot = Uuid::new_v4().to_string();
    let call = queued(&state, &user, &thread, &worker, input, "result-only").await;
    user_db(&state, &user, false, {
        let worker = worker.clone();
        let boot = boot.clone();
        let call = call.clone();
        move |c| {
            register(c, &worker, Some(&boot), Some("0.2.0"))?;
            assert_eq!(claim(c, &worker, Some(&boot))?.unwrap().id, call);
            Ok(())
        }
    })
    .await
    .unwrap();
    let _ = worker_result(
        State(state.clone()),
        AxumPath((user.id.clone(), worker.clone(), call.clone())),
        axum::Extension(user.clone()),
        Json(WorkerResultInput {
            result: json!({"stdout":"done"}),
            failed: false,
            error: None,
        }),
    )
    .await
    .unwrap();
    user_db(&state, &user, false, move |c| {
        let received: Option<i64> = c.query_row(
            "SELECT received_at FROM worker_calls WHERE id=?",
            [&call],
            |r| r.get(0),
        )?;
        assert!(received.is_some());
        Ok(())
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn same_boot_replays_same_ids_new_boot_loses_only_delivered_calls() {
    let (_root, state, user, thread, worker, input) = fixture().await;
    let boot = Uuid::new_v4().to_string();
    let first = queued(&state, &user, &thread, &worker, input, "first").await;
    user_db(&state, &user, false, {
        let worker = worker.clone();
        let boot = boot.clone();
        let first = first.clone();
        move |c| {
            assert!(register(c, &worker, Some(&boot), Some("0.2.0"))?.is_empty());
            assert_eq!(claim(c, &worker, Some(&boot))?.unwrap().id, first);
            assert_eq!(
                register(c, &worker, Some(&boot), Some("0.2.0"))?,
                VecDeque::from([first])
            );
            Ok(())
        }
    })
    .await
    .unwrap();
    let second = queued(&state, &user, &thread, &worker, input, "second").await;
    let next = Uuid::new_v4().to_string();
    user_db(&state, &user, false, {
        let worker = worker.clone();
        let boot = boot.clone();
        let next = next.clone();
        move |c| {
            assert!(register(c, &worker, Some(&next), Some("0.2.0"))?.is_empty());
            assert!(allow_report(c, &worker, Some(&boot)).is_err());
            assert_eq!(claim(c, &worker, Some(&next))?.unwrap().id, second);
            Ok(())
        }
    })
    .await
    .unwrap();
    let history = history_for(&state, &user, thread.id.clone(), 0)
        .await
        .unwrap();
    let lost = history.iter().find(|r| r.kind == "tool_output").unwrap();
    assert_eq!(lost.payload["call_id"], "first");
    assert!(lost.payload["output"].as_str().unwrap().contains("unknown"));
    for _ in 0..2 {
        let _ = worker_result(
            State(state.clone()),
            AxumPath((user.id.clone(), worker.clone(), first.clone())),
            axum::Extension(user.clone()),
            Json(WorkerResultInput {
                result: json!({"stdout":"late actual result"}),
                failed: false,
                error: None,
            }),
        )
        .await
        .unwrap();
    }
    let history = history_for(&state, &user, thread.id, 0).await.unwrap();
    assert_eq!(
        history.iter().filter(|r| r.kind == "tool_output").count(),
        1
    );
    assert_eq!(
        history
            .iter()
            .filter(|r| r.payload["type"] == "late_worker_result")
            .count(),
        1
    );
}

#[tokio::test]
async fn cancelled_deliveries_are_notified_once_to_the_delivering_boot() {
    let (_root, state, user, thread, worker, input) = fixture().await;
    let boot = Uuid::new_v4().to_string();
    let call = queued(&state, &user, &thread, &worker, input, "cancel-notice").await;
    user_db(&state, &user, false, {
        let worker = worker.clone();
        let boot = boot.clone();
        let call = call.clone();
        move |c| {
            register(c, &worker, Some(&boot), Some("0.2.0"))?;
            assert_eq!(claim(c, &worker, Some(&boot))?.unwrap().id, call);
            c.execute(
                "UPDATE worker_calls SET status='cancelled',error='request superseded by a newer input',completed_at=1 WHERE id=?",
                [&call],
            )?;
            Ok(())
        }
    })
    .await
    .unwrap();
    user_db(&state, &user, false, {
        let worker = worker.clone();
        let boot = boot.clone();
        let call = call.clone();
        move |c| {
            assert_eq!(
                cancel_notice(c, &worker, Some(&boot))?.as_deref(),
                Some(call.as_str())
            );
            assert!(cancel_notice(c, &worker, Some(&boot))?.is_none());
            assert!(cancel_notice(c, &worker, Some(&Uuid::new_v4().to_string()))?.is_none());
            let notified: Option<i64> = c.query_row(
                "SELECT cancel_notified_at FROM worker_calls WHERE id=?",
                [&call],
                |r| r.get(0),
            )?;
            assert!(notified.is_some());
            Ok(())
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn upgrade_drains_tools_blocks_new_delivery_and_confirms_actual_version() {
    let (_root, state, user, thread, worker, input) = fixture().await;
    let boot = Uuid::new_v4().to_string();
    let call = queued(&state, &user, &thread, &worker, input, "call").await;
    user_db(&state, &user, false, {
        let worker = worker.clone();
        let boot = boot.clone();
        move |c| {
            register(c, &worker, Some(&boot), Some("0.2.0"))?;
            claim(c, &worker, Some(&boot))?.unwrap();
            queue_upgrade(c, &worker, "v0.2.1")?;
            assert!(ready_upgrade(c, &worker, Some(&boot))?.is_none());
            assert!(claim(c, &worker, Some(&boot))?.is_none());
            Ok(())
        }
    })
    .await
    .unwrap();
    let _ = worker_result(
        State(state.clone()),
        AxumPath((user.id.clone(), worker.clone(), call)),
        axum::Extension(user.clone()),
        Json(WorkerResultInput {
            result: json!({"stdout":"done"}),
            failed: false,
            error: None,
        }),
    )
    .await
    .unwrap();
    user_db(&state, &user, false, {
        let worker = worker.clone();
        let boot = boot.clone();
        move |c| {
            let event = ready_upgrade(c, &worker, Some(&boot))?.unwrap();
            assert_eq!(event["version"], "v0.2.1");
            assert_eq!(event["boot_id"], boot);
            c.execute(
                "UPDATE workers SET upgrade_status='installing' WHERE id=?",
                [&worker],
            )?;
            register(c, &worker, Some(&Uuid::new_v4().to_string()), Some("0.2.1"))?;
            assert_eq!(
                c.query_row(
                    "SELECT upgrade_status FROM workers WHERE id=?",
                    [&worker],
                    |r| r.get::<_, String>(0)
                )?,
                "completed"
            );
            assert!(queue_upgrade(c, &worker, "v0.2.0").is_err());
            queue_upgrade(c, &worker, "v0.2.2")?;
            c.execute(
                "UPDATE workers SET upgrade_status='installing' WHERE id=?",
                [&worker],
            )?;
            register(c, &worker, Some(&Uuid::new_v4().to_string()), Some("0.2.1"))?;
            assert_eq!(
                c.query_row(
                    "SELECT upgrade_status FROM workers WHERE id=?",
                    [&worker],
                    |r| r.get::<_, String>(0)
                )?,
                "failed"
            );
            Ok(())
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn upgrades_require_owner_online_capable_worker_and_browser_authentication() {
    let (_root, state, user, _thread, worker, _) = fixture().await;
    assert_eq!(
        user_db(&state, &user, false, {
            let worker = worker.clone();
            move |c| queue_upgrade(c, &worker, "v0.2.1")
        })
        .await
        .unwrap_err()
        .status,
        StatusCode::CONFLICT
    );
    let other = user_for_subject(&state, "other-user").unwrap();
    create_test_thread(&state, &other).await;
    let error = request_upgrade(
        State(state.clone()),
        axum::Extension(Caller {
            user: other,
            credential: Credential::Session {
                bearer: "fixture".into(),
            },
        }),
        AxumPath(worker.clone()),
    )
    .await
    .unwrap_err();
    assert_eq!(error.status, StatusCode::NOT_FOUND);
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!(
        "http://{}/api/workers/{worker}/upgrade",
        listener.local_addr().unwrap()
    );
    let server = tokio::spawn(async move { axum::serve(listener, app(state)).await.unwrap() });
    assert_eq!(
        reqwest::Client::new()
            .post(url)
            .send()
            .await
            .unwrap()
            .status(),
        StatusCode::UNAUTHORIZED
    );
    server.abort();
}

#[test]
fn remote_upgrade_targets_follow_the_worker_platform() {
    let manifest: Value =
        serde_json::from_str(include_str!("../../../worker-release.json")).unwrap();
    let android = manifest["android"]["version"].as_str().unwrap();
    let cli = manifest["version"].as_str().unwrap();
    assert_eq!(
        recommended_version_for(Some("android 14 (arm64-v8a)")),
        android
    );
    assert_eq!(recommended_version_for(Some(" Android 14 ")), android);
    assert_eq!(recommended_version_for(Some("macos / aarch64")), cli);
    assert_eq!(recommended_version_for(Some("linux / x86_64")), cli);
    assert_eq!(recommended_version_for(None), cli);
}

#[tokio::test]
async fn android_workers_queue_the_android_app_release_for_upgrade() {
    let (_root, state, user, _thread, worker, _) = fixture().await;
    let boot = Uuid::new_v4().to_string();
    user_db(&state, &user, false, {
        let worker = worker.clone();
        let boot = boot.clone();
        move |c| {
            c.execute(
                "UPDATE workers SET platform='android 14 (arm64-v8a)',version='0.1.6' WHERE id=?",
                [&worker],
            )?;
            register(c, &worker, Some(&boot), Some("0.1.6"))?;
            Ok(())
        }
    })
    .await
    .unwrap();
    let _ = request_upgrade(
        State(state.clone()),
        axum::Extension(Caller {
            user: user.clone(),
            credential: Credential::Session {
                bearer: "fixture".into(),
            },
        }),
        AxumPath(worker.clone()),
    )
    .await
    .unwrap();
    user_db(&state, &user, false, {
        let worker = worker.clone();
        let boot = boot.clone();
        move |c| {
            let manifest: Value =
                serde_json::from_str(include_str!("../../../worker-release.json")).unwrap();
            let android = manifest["android"]["version"].as_str().unwrap();
            assert_eq!(
                c.query_row(
                    "SELECT upgrade_version FROM workers WHERE id=?",
                    [&worker],
                    |r| r.get::<_, String>(0)
                )?,
                android
            );
            let event = ready_upgrade(c, &worker, Some(&boot))?.unwrap();
            assert_eq!(event["version"], android);
            assert_eq!(event["boot_id"], boot);
            Ok(())
        }
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn legacy_workers_are_not_replayed_or_silently_assigned_new_boots() {
    let (_root, state, user, thread, worker, input) = fixture().await;
    queued(&state, &user, &thread, &worker, input, "call").await;
    user_db(&state, &user, false, move |c| {
        assert!(register(c, &worker, None, None)?.is_empty());
        claim(c, &worker, None)?.unwrap();
        assert!(register(c, &worker, None, None)?.is_empty());
        assert!(claim(c, &worker, None)?.is_none());
        let boot = Uuid::new_v4().to_string();
        register(c, &worker, Some(&boot), Some("0.2.0"))?;
        assert!(register(c, &worker, None, None).is_err());
        Ok(())
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn doctor_authenticates_without_overwriting_the_live_process_version() {
    let (_root, state, user, _thread, worker, _) = fixture().await;
    user_db(&state, &user, false, {
        let worker = worker.clone();
        move |c| {
            register(c, &worker, Some(&Uuid::new_v4().to_string()), Some("0.2.0"))?;
            Ok(())
        }
    })
    .await
    .unwrap();
    let _ = worker_heartbeat(
        State(state.clone()),
        HeaderMap::new(),
        AxumPath((user.id.clone(), worker.clone())),
        axum::Extension(user.clone()),
        Json(WorkerHeartbeat {
            hostname: Some("doctor".into()),
            version: Some("0.1.4".into()),
        }),
    )
    .await
    .unwrap();
    user_db(&state, &user, false, move |c| {
        assert_eq!(
            c.query_row("SELECT version FROM workers WHERE id=?", [worker], |r| {
                r.get::<_, String>(0)
            })?,
            "0.2.0"
        );
        Ok(())
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn upgrade_drain_includes_foreign_callers() {
    let (_root, state, user, _thread, worker, _input) = fixture().await;
    user_db(&state,&user,false,move|c| {
        register(c,&worker,Some("fixture-boot"),Some("0.2.0"))?;
        c.execute("INSERT INTO worker_calls(id,worker_id,thread_id,caller_user_id,grant_id,input_record_id,name,arguments_json,status,created_at,started_at) VALUES('foreign',?,'foreign-thread','recipient','cycle',500,'bash','{}','delivered',1,1)",[&worker])?;
        queue_upgrade(c,&worker,"0.3.0")?;
        assert!(ready_upgrade(c,&worker,Some("fixture-boot"))?.is_none());
        c.execute("UPDATE worker_calls SET status='completed' WHERE id='foreign'",[])?;
        assert!(ready_upgrade(c,&worker,Some("fixture-boot"))?.is_some());
        Ok(())
    }).await.unwrap();
}

#[tokio::test]
async fn outbound_owned_bash_gets_a_fresh_thread_token_without_persisting_it() {
    let (_root, state, user, thread, worker, input) = fixture().await;
    let boot = "boot-token-test";
    let (owned_call, shared_call, image_call) = user_db(&state, &user, false, {
        let worker = worker.clone();
        let thread_id = thread.id.clone();
        move |c| {
            register(c, &worker, Some(boot), Some("0.5.0"))?;
            c.execute(
                "INSERT INTO worker_calls(id,worker_id,thread_id,input_record_id,name,arguments_json,status,created_at) VALUES('owned-bash',?,?,?,'bash',?,'queued',1)",
                params![worker, thread_id, input, r#"{"command":"echo ok","timeout_seconds":90}"#],
            )?;
            c.execute(
                "INSERT INTO worker_calls(id,worker_id,thread_id,caller_user_id,grant_id,input_record_id,name,arguments_json,status,created_at) VALUES('shared-bash',?,?,?,'grant-1',?,'bash',?,'queued',2)",
                params![worker, "foreign-thread", "other-user", input, r#"{"command":"echo shared"}"#],
            )?;
            c.execute(
                "INSERT INTO worker_calls(id,worker_id,thread_id,input_record_id,name,arguments_json,status,created_at) VALUES('owned-img',?,?,?,'view_image',?,'queued',3)",
                params![worker, thread_id, input, r#"{"path":"/tmp/a.png"}"#],
            )?;
            let owned = claim(c, &worker, Some(boot))?.expect("owned bash claimed");
            // Manually construct shared call row as call_row would load it (bypassing foreign caller DB check).
            let shared = c.query_row(
                "SELECT id,thread_id,input_record_id,name,arguments_json,caller_user_id IS NOT NULL FROM worker_calls WHERE id='shared-bash'",
                [],
                call_row,
            )?;
            let img = c.query_row(
                "SELECT id,thread_id,input_record_id,name,arguments_json,caller_user_id IS NOT NULL FROM worker_calls WHERE id='owned-img'",
                [],
                call_row,
            )?;
            Ok((owned, shared, img))
        }
    })
    .await
    .unwrap();

    assert!(!owned_call.is_shared);
    assert!(shared_call.is_shared);

    let prepared_owned = prepare_outbound_call(&state, &user, owned_call).await;
    let token = prepared_owned.arguments["env"][thread_tokens::ENV_VAR]
        .as_str()
        .expect("owned bash receives CYBION_THREAD_TOKEN");
    let parts: Vec<&str> = token.split('.').collect();
    assert_eq!(parts.len(), 3, "token is a 3-part JWT");
    let claims: Value = serde_json::from_slice(
        &base64::engine::general_purpose::URL_SAFE_NO_PAD
            .decode(parts[1])
            .unwrap(),
    )
    .unwrap();
    assert_eq!(claims["iss"], thread_tokens::ISSUER);
    assert_eq!(claims["sub"], thread.id);
    assert_eq!(claims["user_id"], user.id);
    assert_eq!(
        claims["exp"].as_i64().unwrap() - claims["iat"].as_i64().unwrap(),
        120
    );

    // SQLite never persists the minted token.
    let stored_args: String = user_db(&state, &user, false, |c| {
        Ok(c.query_row(
            "SELECT arguments_json FROM worker_calls WHERE id='owned-bash'",
            [],
            |r| r.get(0),
        )?)
    })
    .await
    .unwrap();
    assert!(!stored_args.contains(thread_tokens::ENV_VAR));
    assert!(!stored_args.contains(token));

    // Shared workers and non-bash tools never receive a Thread token.
    let prepared_shared = prepare_outbound_call(&state, &user, shared_call).await;
    assert!(prepared_shared.arguments.get("env").is_none());

    let prepared_image = prepare_outbound_call(&state, &user, image_call).await;
    assert!(prepared_image.arguments.get("env").is_none());
}
