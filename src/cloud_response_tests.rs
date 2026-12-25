use super::tests::{
    create_test_thread, insert_record, insert_upstream, read_http_request, read_json_request,
    test_state,
};
use super::*;
use crate::responses::{ResponseCompleted, ResponseEvent};
use tokio::io::AsyncWriteExt;

async fn input_record(state: &AppState, user: &User, thread: &ThreadView) -> i64 {
    let id = thread.id.clone();
    user_db(state, user, false, move |connection| {
        connection.execute("UPDATE threads SET status='running' WHERE id=?", [&id])?;
        Ok(insert_record(
            connection,
            &id,
            "input",
            json!({"role":"user","content":"hello"}),
        ))
    })
    .await
    .unwrap()
}

/// An input record whose message carries the given image data URLs, the shape
/// the composer produces for pasted pictures.
async fn input_record_with_images(
    state: &AppState,
    user: &User,
    thread: &ThreadView,
    images: &[&str],
) -> i64 {
    let id = thread.id.clone();
    let mut content = vec![json!({"type":"input_text","text":"make variants"})];
    for image in images {
        content.push(json!({"type":"input_image","image_url":image}));
    }
    user_db(state, user, false, move |connection| {
        connection.execute("UPDATE threads SET status='running' WHERE id=?", [&id])?;
        Ok(insert_record(
            connection,
            &id,
            "input",
            json!({"role":"user","content":content}),
        ))
    })
    .await
    .unwrap()
}

/// Sets the per-thread image generation model; an empty string disables the
/// tool for the Thread even when the account default enables it.
async fn set_thread_image_generation_model(
    state: &AppState,
    user: &User,
    thread_id: &str,
    model: &str,
) {
    let thread_id = thread_id.to_owned();
    let model = model.to_owned();
    user_db(state, user, false, move |connection| {
        connection.execute(
            "UPDATE threads SET image_generation_model=? WHERE id=?",
            params![model, thread_id],
        )?;
        Ok(())
    })
    .await
    .unwrap();
}

fn completed(id: &str, end_turn: bool) -> ResponseEvent {
    ResponseEvent::Completed(
        serde_json::from_value::<ResponseCompleted>(json!({"id":id,"end_turn":end_turn})).unwrap(),
    )
}

#[tokio::test]
async fn thread_persists_deltas_and_dispatches_worker_before_response_completed() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "streaming-user").unwrap();
    let thread = create_test_thread(&state, &user).await;
    let input = input_record(&state, &user, &thread).await;
    let worker_id = "00000000-0000-4000-8000-000000000001";
    user_db(&state, &user, false, move |connection| {
        connection.execute("INSERT INTO workers(id,label,token_hash,created_at,last_seen_at,status) VALUES(?,'fixture',?,?,?,'online')", params![worker_id, hash_secret("fixture-token"), now(), now()])?;
        Ok(())
    }).await.unwrap();
    let spec = AuditSpec {
        user: user.clone(),
        input_record_id: Some(input),
        thread_id: thread.id.clone(),
        request_kind: "inference".to_owned(),
        model: "fixture".to_owned(),
        reasoning_effort: Some("high".to_owned()),
        idx_head: input,
        idx_tail: input,
    };
    let audit_id = begin_reasoning_audit(&state, &spec).await.unwrap();
    let (tx, mut rx) = tokio::sync::mpsc::channel(16);
    let stream: ResponseStream =
        Box::pin(async_stream::stream! { while let Some(event) = rx.recv().await { yield event } });
    let task = tokio::spawn({
        let state = state.clone();
        async move { consume_response_events(&state, Some(&spec), Some(audit_id), stream).await }
    });
    tx.send(Ok(ResponseEvent::Created {
        response_id: Some("r".to_owned()),
    }))
    .await
    .unwrap();
    tx.send(Ok(ResponseEvent::OutputItemAdded(
        ResponseItem::from_value(
            json!({"type":"message","id":"m","role":"assistant","content":[]}),
        )
        .unwrap(),
    )))
    .await
    .unwrap();
    tx.send(Ok(ResponseEvent::OutputTextDelta {
        delta: "live text".to_owned(),
        item_id: Some("m".to_owned()),
        content_index: Some(0),
    }))
    .await
    .unwrap();
    tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            if let Some(view) = response_for(&state, &user, thread.id.clone())
                .await
                .unwrap()
                && view
                    .response
                    .output
                    .first()
                    .is_some_and(|entry| entry.item.text() == "live text")
            {
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert_eq!(
        history_for(&state, &user, thread.id.clone(), 0)
            .await
            .unwrap()
            .len(),
        1,
        "partial deltas do not enter replay history"
    );
    tx.send(Ok(ResponseEvent::OutputItemDone(ResponseItem::from_value(json!({"type":"message","id":"m","role":"assistant","content":[{"type":"output_text","text":"final text"}]})).unwrap()))).await.unwrap();
    let tool = ResponseItem::from_value(json!({"type":"custom_tool_call","id":"ct","call_id":"custom-1","name":"bash","input":json!({"worker_id":worker_id,"summary":"inspect the Worker","command":"pwd"}).to_string()})).unwrap();
    tx.send(Ok(ResponseEvent::OutputItemDone(tool.clone())))
        .await
        .unwrap();
    let worker_call = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            let value: Option<String> = user_db(&state, &user, false, |connection| {
                connection
                    .query_row(
                        "SELECT id FROM worker_calls WHERE responses_call_id='custom-1'",
                        [],
                        |row| row.get(0),
                    )
                    .optional()
                    .map_err(ApiError::from)
            })
            .await
            .unwrap();
            if let Some(value) = value {
                break value;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .unwrap();
    assert!(
        !task.is_finished(),
        "Worker must be queued while the SSE is still open"
    );
    let records = history_for(&state, &user, thread.id.clone(), 0)
        .await
        .unwrap();
    assert_eq!(
        records
            .iter()
            .filter(|r| r.kind == "response_output")
            .count(),
        2
    );
    user_db(&state, &user, false, move |c| {
        assert!(worker_protocol::claim(c, worker_id, None)?.is_some());
        Ok(())
    })
    .await
    .unwrap();
    let _ = worker_result(
        State(state.clone()),
        AxumPath((user.id.clone(), worker_id.to_owned(), worker_call)),
        axum::Extension(user.clone()),
        Json(WorkerResultInput {
            result: json!({"stdout":"fixture"}),
            failed: false,
            error: None,
        }),
    )
    .await
    .unwrap();
    tx.send(Ok(ResponseEvent::OutputItemDone(tool)))
        .await
        .unwrap();
    tx.send(Ok(completed("r", true))).await.unwrap();
    let result = task.await.unwrap().unwrap();
    assert_eq!(result.output_items.len(), 2);
    assert_eq!(
        result.tool_calls.len(),
        1,
        "duplicate done must not execute twice"
    );
    let history = history_for(&state, &user, thread.id.clone(), 0)
        .await
        .unwrap();
    let output = history.iter().find(|r| r.kind == "tool_output").unwrap();
    assert_eq!(output.payload["type"], "custom_tool_call_output");
    assert_eq!(output.payload["call_id"], "custom-1");
    let replay = replayable_context_items(
        history
            .iter()
            .map(|r| r.payload.clone())
            .collect::<Vec<_>>(),
    );
    assert_eq!(
        replay.iter().filter(|r| r["call_id"] == "custom-1").count(),
        2
    );
    let recorded: Option<String> = user_db(&state, &user, false, move |connection| {
        connection
            .query_row(
                "SELECT reasoning_effort FROM reasoning_audits WHERE id=?",
                [audit_id],
                |row| row.get(0),
            )
            .optional()
            .map_err(ApiError::from)
    })
    .await
    .unwrap();
    assert_eq!(recorded.as_deref(), Some("high"));
    let other = user_for_subject(&state, "other-user").unwrap();
    assert!(
        response_for(&state, &other, thread.id.clone())
            .await
            .is_err()
    );
    input_record(&state, &user, &thread).await;
    assert!(
        response_for(&state, &user, thread.id.clone())
            .await
            .unwrap()
            .is_none(),
        "old request previews must not leak into the new input"
    );
    let error = enqueue_worker_call(
        &state,
        &user,
        worker_id,
        &thread.id,
        input,
        "stale".to_owned(),
        "function_call_output".to_owned(),
        "bash".to_owned(),
        json!({"worker_id":worker_id,"summary":"inspect the Worker","command":"pwd"}),
    )
    .await
    .unwrap_err();
    assert!(
        error.is_cancelled(),
        "a superseded request must not dispatch another Worker call"
    );
}

#[tokio::test]
async fn false_end_turn_continues_and_preserves_commentary_phase_in_replay() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "continuation-user").unwrap();
    let thread = create_test_thread(&state, &user).await;
    let input = input_record(&state, &user, &thread).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let mut requests = Vec::new();
        for (index, phase, text) in [(1, "commentary", "working"), (2, "final_answer", "done")] {
            let (mut socket, _) = listener.accept().await.unwrap();
            requests.push(read_json_request(&mut socket).await);
            let body = json!({"id":format!("r{index}"),"end_turn":index==2,"output":[{"id":format!("m{index}"),"type":"message","role":"assistant","phase":phase,"content":[{"type":"output_text","text":text}]}]}).to_string();
            socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).as_bytes()).await.unwrap();
        }
        requests
    });
    let upstream = Upstream {
        name: "fixture".to_owned(),
        base_url: format!("http://{address}"),
        api_key: "fixture".to_owned(),
    };
    let (_tx, mut rx) = watch::channel(false);
    let (_, text) = tokio::time::timeout(
        Duration::from_secs(5),
        request_agent(&state, &user, &thread, &upstream, input, &mut rx),
    )
    .await
    .unwrap()
    .unwrap();
    assert_eq!(text, "done");
    let requests = server.await.unwrap();
    assert!(
        requests[1]["input"]
            .as_array()
            .unwrap()
            .iter()
            .any(|item| item["phase"] == "commentary" && item["content"][0]["text"] == "working")
    );
    assert_eq!(
        history_for(&state, &user, thread.id, 0)
            .await
            .unwrap()
            .iter()
            .filter(|r| r.kind == "response_output")
            .count(),
        2
    );
}

#[tokio::test]
async fn invalid_custom_tools_are_answered_with_the_matching_output_type() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "invalid-tool-user").unwrap();
    let thread = create_test_thread(&state, &user).await;
    let input = input_record(&state, &user, &thread).await;
    let tool = ResponseItem::from_value(json!({"type":"custom_tool_call","id":"ct","name":"bash","call_id":"custom-id","input":"raw input without a Worker"})).unwrap();
    assert!(matches!(
        start_response_tool(&state, &user, &thread, input, &tool)
            .await
            .unwrap(),
        Some(PendingToolCall::Answered(_))
    ));
    let history = history_for(&state, &user, thread.id, 0).await.unwrap();
    assert_eq!(history.last().unwrap().payload["call_id"], "custom-id");
    assert_eq!(
        history.last().unwrap().payload["type"],
        "custom_tool_call_output"
    );
    assert!(
        history.last().unwrap().payload["output"]
            .as_str()
            .unwrap()
            .contains("worker_id")
    );
}

async fn tool_output(
    state: &AppState,
    user: &User,
    thread: &ThreadView,
    input: i64,
    call_id: &str,
    name: &str,
    arguments: Value,
) -> Value {
    let tool = ResponseItem::from_value(json!({
        "type":"function_call",
        "id":format!("fc-{call_id}"),
        "call_id":call_id,
        "name":name,
        "arguments":arguments.to_string()
    }))
    .unwrap();
    assert!(matches!(
        start_response_tool(state, user, thread, input, &tool)
            .await
            .unwrap(),
        Some(PendingToolCall::Answered(_))
    ));
    let history = history_for(state, user, thread.id.clone(), 0)
        .await
        .unwrap();
    let output = history.last().unwrap();
    assert_eq!(output.kind, "tool_output");
    assert_eq!(output.payload["type"], "function_call_output");
    assert_eq!(output.payload["call_id"], call_id);
    serde_json::from_str(output.payload["output"].as_str().unwrap()).unwrap()
}

/// The Manual tree the way the browser route serves it: the same resolution the
/// Controller uses before it binds a Manual to a Thread.
async fn context_tree(state: &AppState, user: &User, id: &str) -> Value {
    let view = read_manual_for(state, user, id.to_owned(), common_manuals::SOURCE_LANGUAGE)
        .await
        .unwrap();
    serde_json::to_value(view).unwrap()
}

#[tokio::test]
async fn a_manual_tree_lists_direct_children_and_reaches_further_levels_without_workers() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "manual-tree-user").unwrap();
    // The inserts below open the user database without creating it, so the
    // Thread that materializes it comes first.
    let _thread = create_test_thread(&state, &user).await;
    let parent = "00000000-0000-4000-8000-000000000099";
    let child_z = "00000000-0000-4000-8000-000000000100";
    let child_a = "00000000-0000-4000-8000-000000000101";
    let child_b = "00000000-0000-4000-8000-000000000102";
    let grandchild = "00000000-0000-4000-8000-000000000103";
    let unrelated = "00000000-0000-4000-8000-000000000104";
    user_db(&state, &user, false, move |connection| {
        for (id, name, content, parent_id) in [
            (
                parent,
                "Root",
                "Cybion user-authored content is preserved",
                None,
            ),
            (child_z, "Zulu", "child Z content", Some(parent)),
            (child_b, "Alpha", "child B content", Some(parent)),
            (child_a, "Alpha", "child A content", Some(parent)),
            (
                grandchild,
                "Grandchild",
                "grandchild content",
                Some(child_a),
            ),
            (unrelated, "Unrelated", "unrelated content", None),
        ] {
            connection.execute(
                "INSERT INTO manuals(id,name,description,content,parent_id) VALUES(?,?,?,?,?)",
                params![id, name, format!("Metadata for {name}"), content, parent_id],
            )?;
        }
        Ok(())
    })
    .await
    .unwrap();
    let content = context_tree(&state, &user, parent).await;
    assert_eq!(
        content,
        json!({
            "id":parent,
            "name":"Root",
            "description":"Metadata for Root",
            "content":"Cybion user-authored content is preserved",
            "parent_id":null,
            "sort_key":"",
            "locked":false,
            "children":[
                {"manual_id":child_a,"name":"Alpha","description":"Metadata for Alpha"},
                {"manual_id":child_b,"name":"Alpha","description":"Metadata for Alpha"},
                {"manual_id":child_z,"name":"Zulu","description":"Metadata for Zulu"}
            ]
        })
    );
    let Json(api_content) = read_manual_api(
        State(state.clone()),
        axum::Extension(Caller {
            user: user.clone(),
            credential: Credential::Session {
                bearer: String::new(),
            },
        }),
        AxumPath(parent.to_owned()),
        Query(common_manuals::LanguageQuery { lang: None }),
    )
    .await
    .unwrap();
    assert_eq!(serde_json::to_value(api_content).unwrap(), content);
    let child = context_tree(
        &state,
        &user,
        content["children"][0]["manual_id"].as_str().unwrap(),
    )
    .await;
    assert_eq!(child["id"], child_a);
    assert_eq!(child["parent_id"], parent);
    assert_eq!(child["content"], "child A content");
    assert_eq!(
        child["children"],
        json!([
            {"manual_id":grandchild,"name":"Grandchild","description":"Metadata for Grandchild"}
        ])
    );
    let leaf = context_tree(
        &state,
        &user,
        child["children"][0]["manual_id"].as_str().unwrap(),
    )
    .await;
    assert_eq!(leaf["id"], grandchild);
    assert_eq!(leaf["content"], "grandchild content");
    assert_eq!(leaf["children"], json!([]));
    let worker_calls: i64 = user_db(&state, &user, false, |connection| {
        connection
            .query_row("SELECT COUNT(*) FROM worker_calls", [], |row| row.get(0))
            .map_err(ApiError::from)
    })
    .await
    .unwrap();
    assert_eq!(worker_calls, 0);
}

#[tokio::test]
async fn a_manual_tree_cannot_disclose_another_users_nodes() {
    let (_root, state) = test_state();
    let owner = user_for_subject(&state, "manual-owner").unwrap();
    let other = user_for_subject(&state, "manual-other").unwrap();
    let foreign = "00000000-0000-4000-8000-000000000099";
    user_db(&state, &owner, true, move |connection| {
        connection.execute(
            "INSERT INTO manuals(id,name,description,content) VALUES(?,'Private','Private description','Private content')",
            [foreign],
        )?;
        Ok(())
    }).await.unwrap();
    for id in [foreign, "00000000-0000-4000-8000-000000000098"] {
        let error = read_manual_for(
            &state,
            &other,
            id.to_owned(),
            common_manuals::SOURCE_LANGUAGE,
        )
        .await
        .expect_err("another user's Manual must not resolve");
        assert_eq!(error.status, axum::http::StatusCode::NOT_FOUND);
    }
    let error = read_manual_for(
        &state,
        &other,
        "invalid-id".to_owned(),
        common_manuals::SOURCE_LANGUAGE,
    )
    .await
    .expect_err("a malformed id is refused");
    assert!(error.status.is_client_error());
}

async fn context_place(state: &AppState, user: &User, id: &str) -> (Option<String>, String) {
    let id = id.to_owned();
    user_db(state, user, false, move |connection| {
        connection
            .query_row(
                "SELECT parent_id,sort_key FROM manuals WHERE id=?",
                [&id],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .map_err(Into::into)
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn write_manual_update_meta_and_replace_and_edit_content() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "write-manual-user").unwrap();
    let thread = create_test_thread(&state, &user).await;
    let input = input_record(&state, &user, &thread).await;
    let parent = "00000000-0000-4000-8000-0000000000c0";
    let child = "00000000-0000-4000-8000-0000000000c1";
    user_db(&state, &user, true, move |connection| {
        connection.execute(
            "INSERT INTO manuals(id,name,description,content) VALUES(?,'Handbook','Read when the handbook matters','handbook body')",
            [parent],
        )?;
        connection.execute(
            "INSERT INTO manuals(id,name,description,content) VALUES(?,'Notes','Read when notes matter','alpha beta gamma')",
            [child],
        )?;
        Ok(())
    })
    .await
    .unwrap();

    let initial_sha = content_sha256("alpha beta gamma");
    let meta_updated = tool_output(
        &state,
        &user,
        &thread,
        input,
        "write-meta",
        "write_manual",
        json!({
            "action": "update_meta",
            "manual_id": child,
            "name": "Notes v2",
            "description": "Read when notes changed",
            "parent_id": parent,
        }),
    )
    .await;
    assert_eq!(
        meta_updated,
        json!({
            "id": child,
            "name": "Notes v2",
            "description": "Read when notes changed",
            "parent_id": parent,
            "trashed": false,
            "content_sha256": initial_sha,
        })
    );

    // Multi-step atomic edit in order: step 2 matches text produced by step 1.
    let edited = tool_output(
        &state,
        &user,
        &thread,
        input,
        "write-edit-multi",
        "write_manual",
        json!({
            "action": "edit",
            "manual_id": child,
            "expected_sha256": initial_sha,
            "edits": [
                {"old_string": "beta", "new_string": "BETA"},
                {"old_string": "BETA gamma", "new_string": "BETA GAMMA"},
            ],
        }),
    )
    .await;
    let edited_sha = content_sha256("alpha BETA GAMMA");
    assert_eq!(edited["content_sha256"], json!(edited_sha));

    // Explicit replace updates the whole body when CAS matches.
    let replaced = tool_output(
        &state,
        &user,
        &thread,
        input,
        "write-replace",
        "write_manual",
        json!({
            "action": "replace",
            "manual_id": child,
            "expected_sha256": edited_sha,
            "content": "new body",
        }),
    )
    .await;
    let replaced_sha = content_sha256("new body");
    assert_eq!(replaced["content_sha256"], json!(replaced_sha));

    let stored = user_db(&state, &user, false, move |connection| {
        connection
            .query_row(
                "SELECT name,description,content,parent_id,trashed_at FROM manuals WHERE id=?",
                [child],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, String>(2)?,
                        row.get::<_, Option<String>>(3)?,
                        row.get::<_, Option<i64>>(4)?,
                    ))
                },
            )
            .map_err(Into::into)
    })
    .await
    .unwrap();
    assert_eq!(
        stored,
        (
            "Notes v2".to_owned(),
            "Read when notes changed".to_owned(),
            "new body".to_owned(),
            Some(parent.to_owned()),
            None,
        )
    );

    // Explicit null parent moves the Manual back to the top level without expected_sha256.
    let top_level = tool_output(
        &state,
        &user,
        &thread,
        input,
        "write-root",
        "write_manual",
        json!({"action": "update_meta", "manual_id": child, "parent_id": null}),
    )
    .await;
    assert_eq!(
        top_level,
        json!({
            "id": child,
            "name": "Notes v2",
            "description": "Read when notes changed",
            "parent_id": null,
            "trashed": false,
            "content_sha256": replaced_sha,
        })
    );

    // Empty update_meta and legacy "TRASH" parent_id are rejected.
    let empty_meta = tool_output(
        &state,
        &user,
        &thread,
        input,
        "write-meta-empty",
        "write_manual",
        json!({"action": "update_meta", "manual_id": child}),
    )
    .await;
    assert!(
        empty_meta["error"]
            .as_str()
            .unwrap()
            .contains("at least one"),
        "unexpected output: {empty_meta}"
    );
    let legacy_trash = tool_output(
        &state,
        &user,
        &thread,
        input,
        "write-meta-legacy-trash",
        "write_manual",
        json!({"action": "update_meta", "manual_id": child, "parent_id": "TRASH"}),
    )
    .await;
    assert!(
        legacy_trash["error"].is_string(),
        "unexpected output: {legacy_trash}"
    );
}

#[tokio::test]
async fn write_manual_edit_and_replace_enforce_cas_and_exact_once_atomicity() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "write-manual-cas-user").unwrap();
    let thread = create_test_thread(&state, &user).await;
    let input = input_record(&state, &user, &thread).await;

    // Create an empty Manual, then initialize it via replace with empty-string SHA-256.
    let created = tool_output(
        &state,
        &user,
        &thread,
        input,
        "cas-create-empty",
        "write_manual",
        json!({"action": "create", "name": "CAS Doc"}),
    )
    .await;
    let id = created["id"].as_str().unwrap().to_owned();
    let empty_sha = content_sha256("");
    assert_eq!(created["content_sha256"], json!(empty_sha));
    assert_eq!(empty_sha.len(), 64);

    // Replace on empty Manual succeeds when CAS matches.
    let initialized = tool_output(
        &state,
        &user,
        &thread,
        input,
        "cas-replace-empty",
        "write_manual",
        json!({
            "action": "replace",
            "manual_id": id,
            "expected_sha256": empty_sha,
            "content": "foo bar foo baz",
        }),
    )
    .await;
    let v1_sha = content_sha256("foo bar foo baz");
    assert_eq!(initialized["content_sha256"], json!(v1_sha));

    // Short prefix and stale SHA-256 are rejected for both edit and replace.
    let short_prefix = &v1_sha[..16];
    for (call_id, args) in [
        (
            "cas-edit-prefix",
            json!({
                "action": "edit",
                "manual_id": id,
                "expected_sha256": short_prefix,
                "edits": [{"old_string": "bar", "new_string": "BAR"}],
            }),
        ),
        (
            "cas-replace-prefix",
            json!({
                "action": "replace",
                "manual_id": id,
                "expected_sha256": short_prefix,
                "content": "overwrite",
            }),
        ),
        (
            "cas-edit-stale",
            json!({
                "action": "edit",
                "manual_id": id,
                "expected_sha256": empty_sha,
                "edits": [{"old_string": "bar", "new_string": "BAR"}],
            }),
        ),
        (
            "cas-replace-stale",
            json!({
                "action": "replace",
                "manual_id": id,
                "expected_sha256": empty_sha,
                "content": "overwrite",
            }),
        ),
    ] {
        let rejected =
            tool_output(&state, &user, &thread, input, call_id, "write_manual", args).await;
        let error = rejected["error"].as_str().unwrap_or_default();
        assert!(
            !error.is_empty(),
            "{call_id}: expected error, got {rejected}"
        );
        if call_id.ends_with("stale") {
            assert!(error.contains(&empty_sha), "{call_id}: {rejected}");
            assert!(error.contains(&v1_sha), "{call_id}: {rejected}");
        } else {
            assert!(error.contains("64-character"), "{call_id}: {rejected}");
        }
    }

    // Exact-once violations roll back the entire batch:
    // step 1 would match, step 2 matches 0 times or 2 times -> DB remains untouched.
    let zero_match = tool_output(
        &state,
        &user,
        &thread,
        input,
        "cas-edit-zero",
        "write_manual",
        json!({
            "action": "edit",
            "manual_id": id,
            "expected_sha256": v1_sha,
            "edits": [
                {"old_string": "bar", "new_string": "BAR"},
                {"old_string": "missing", "new_string": "x"},
            ],
        }),
    )
    .await;
    let zero_err = zero_match["error"].as_str().unwrap();
    assert!(
        zero_err.contains("edit #2") && zero_err.contains("0 times"),
        "{zero_match}"
    );

    let multi_match = tool_output(
        &state,
        &user,
        &thread,
        input,
        "cas-edit-multi-match",
        "write_manual",
        json!({
            "action": "edit",
            "manual_id": id,
            "expected_sha256": v1_sha,
            "edits": [
                {"old_string": "bar", "new_string": "BAR"},
                {"old_string": "foo", "new_string": "FOO"},
            ],
        }),
    )
    .await;
    let multi_err = multi_match["error"].as_str().unwrap();
    assert!(
        multi_err.contains("edit #2") && multi_err.contains("2 times"),
        "{multi_match}"
    );

    let empty_old = tool_output(
        &state,
        &user,
        &thread,
        input,
        "cas-edit-empty-old",
        "write_manual",
        json!({
            "action": "edit",
            "manual_id": id,
            "expected_sha256": v1_sha,
            "edits": [{"old_string": "", "new_string": "x"}],
        }),
    )
    .await;
    assert!(
        empty_old["error"]
            .as_str()
            .unwrap()
            .contains("must not be empty"),
        "{empty_old}"
    );

    let empty_edits = tool_output(
        &state,
        &user,
        &thread,
        input,
        "cas-edit-empty-list",
        "write_manual",
        json!({
            "action": "edit",
            "manual_id": id,
            "expected_sha256": v1_sha,
            "edits": [],
        }),
    )
    .await;
    assert!(
        empty_edits["error"]
            .as_str()
            .unwrap()
            .contains("at least one"),
        "{empty_edits}"
    );

    // Verify none of the failed attempts mutated the stored content.
    let stored: String = user_db(&state, &user, false, {
        let id = id.clone();
        move |connection| {
            connection
                .query_row("SELECT content FROM manuals WHERE id=?", [&id], |row| {
                    row.get(0)
                })
                .map_err(Into::into)
        }
    })
    .await
    .unwrap();
    assert_eq!(stored, "foo bar foo baz");
}

#[tokio::test]
async fn load_manual_injection_carries_matching_content_sha256() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "load-sha256-user").unwrap();
    let thread = create_test_thread(&state, &user).await;
    let input = input_record(&state, &user, &thread).await;

    let created = tool_output(
        &state,
        &user,
        &thread,
        input,
        "sha-create",
        "write_manual",
        json!({
            "action": "create",
            "name": "Hash Check",
            "description": "Read to verify content_sha256",
            "content": "line 1\nline 2",
        }),
    )
    .await;
    let id = created["id"].as_str().unwrap().to_owned();
    let expected_sha = content_sha256("line 1\nline 2");
    assert_eq!(created["content_sha256"], json!(expected_sha));

    let loaded = tool_output(
        &state,
        &user,
        &thread,
        input,
        "sha-load",
        "load_manual",
        json!({"manual_id": id}),
    )
    .await;
    assert_eq!(loaded["loaded"], json!(true));

    let injected_payload: Value = user_db(&state, &user, false, {
        let thread_id = thread.id.clone();
        move |connection| {
            let tail: i64 = connection.query_row(
                "SELECT MAX(id) FROM history_records WHERE thread_id=?",
                [&thread_id],
                |row| row.get(0),
            )?;
            let appended = manual_loads::append_injections(connection, &thread_id, tail)?;
            assert!(appended.is_some());
            let raw: String = connection.query_row(
                "SELECT payload FROM history_records WHERE thread_id=? AND kind='activity' AND json_extract(payload,'$.type')='manual_loaded' ORDER BY id DESC LIMIT 1",
                [&thread_id],
                |row| row.get(0),
            )?;
            serde_json::from_str(&raw).map_err(ApiError::internal)
        }
    })
    .await
    .unwrap();
    assert_eq!(injected_payload["manual"]["id"], json!(id));
    assert_eq!(
        injected_payload["manual"]["content_sha256"],
        json!(expected_sha)
    );
    let notice = manual_loads::notice_message(&injected_payload).unwrap();
    assert!(notice["content"].as_str().unwrap().contains(&expected_sha));
}

#[tokio::test]
async fn write_manual_trash_hides_the_manual_and_its_subtree_from_the_tools() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "manual-trash-user").unwrap();
    let thread = create_test_thread(&state, &user).await;
    let input = input_record(&state, &user, &thread).await;
    let parent = "00000000-0000-4000-8000-0000000000d0";
    let child = "00000000-0000-4000-8000-0000000000d1";
    let sibling = "00000000-0000-4000-8000-0000000000d2";
    user_db(&state, &user, true, move |connection| {
        connection.execute(
            "INSERT INTO manuals(id,name,description,content) VALUES(?,'Trashed parent','Read when trashed','parent body')",
            [parent],
        )?;
        connection.execute(
            "INSERT INTO manuals(id,name,description,content,parent_id) VALUES(?,'Trashed child','Read when nested','child body',?)",
            params![child, parent],
        )?;
        connection.execute(
            "INSERT INTO manuals(id,name,description,content) VALUES(?,'Kept sibling','Read when kept','sibling body')",
            [sibling],
        )?;
        Ok(())
    })
    .await
    .unwrap();

    let trashed = tool_output(
        &state,
        &user,
        &thread,
        input,
        "trash-write",
        "write_manual",
        json!({"action": "trash", "manual_id": parent}),
    )
    .await;
    assert_eq!(
        trashed,
        json!({
            "id": parent,
            "name": "Trashed parent",
            "description": "Read when trashed",
            "parent_id": null,
            "trashed": true,
            "content_sha256": content_sha256("parent body"),
        })
    );

    let listed = tool_output(
        &state,
        &user,
        &thread,
        input,
        "trash-list",
        "list_manuals",
        json!({}),
    )
    .await;
    let names: Vec<&str> = listed["manuals"]
        .as_array()
        .unwrap()
        .iter()
        .map(|manual| manual["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"Kept sibling"));
    assert!(!names.contains(&"Trashed parent"));
    assert!(!names.contains(&"Trashed child"));

    for id in [parent, child] {
        let error = read_manual_for(
            &state,
            &user,
            id.to_owned(),
            common_manuals::SOURCE_LANGUAGE,
        )
        .await
        .expect_err("a trashed Manual stays hidden");
        assert_eq!(error.status, axum::http::StatusCode::NOT_FOUND);
    }
    let write_again = tool_output(
        &state,
        &user,
        &thread,
        input,
        "trash-write-again",
        "write_manual",
        json!({"action": "update_meta", "manual_id": parent, "name": "Nope"}),
    )
    .await;
    assert_eq!(write_again, json!({"error": "manual not found"}));
    let trashed_at: Option<i64> = user_db(&state, &user, false, move |connection| {
        connection
            .query_row(
                "SELECT trashed_at FROM manuals WHERE id=?",
                [parent],
                |row| row.get(0),
            )
            .map_err(Into::into)
    })
    .await
    .unwrap();
    assert!(trashed_at.is_some());
}

#[tokio::test]
async fn write_manual_trash_keeps_the_original_place_for_restore() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "manual-restore-user").unwrap();
    let thread = create_test_thread(&state, &user).await;
    let input = input_record(&state, &user, &thread).await;
    let parent = "00000000-0000-4000-8000-0000000000e0";
    let child = "00000000-0000-4000-8000-0000000000e1";
    let other = "00000000-0000-4000-8000-0000000000e2";
    user_db(&state, &user, true, move |connection| {
        connection.execute(
            "INSERT INTO manuals(id,name,description,content) VALUES(?,'Parent','Read when parent matters','parent body')",
            [parent],
        )?;
        connection.execute(
            "INSERT INTO manuals(id,name,description,content,parent_id) VALUES(?,'Child','Read when child matters','child body',?)",
            params![child, parent],
        )?;
        connection.execute(
            "INSERT INTO manuals(id,name,description,content) VALUES(?,'Other','Read when other matters','other body')",
            [other],
        )?;
        Ok(())
    })
    .await
    .unwrap();
    let before = context_place(&state, &user, child).await;

    let trashed = tool_output(
        &state,
        &user,
        &thread,
        input,
        "restore-trash",
        "write_manual",
        json!({"action": "trash", "manual_id": child}),
    )
    .await;
    assert_eq!(trashed["trashed"], json!(true));
    assert_eq!(context_place(&state, &user, child).await, before);
    let children = context_tree(&state, &user, parent).await;
    assert_eq!(children["children"], json!([]));
    let Json(views) = list_manuals(
        State(state.clone()),
        axum::Extension(Caller {
            user: user.clone(),
            credential: Credential::Session {
                bearer: String::new(),
            },
        }),
    )
    .await
    .unwrap();
    let listed = views.iter().find(|view| view.id == child).unwrap();
    assert!(listed.trashed_at.is_some());

    // A Manual cannot move under a hidden one.
    let blocked = tool_output(
        &state,
        &user,
        &thread,
        input,
        "restore-blocked",
        "write_manual",
        json!({"action": "update_meta", "manual_id": other, "parent_id": child}),
    )
    .await;
    assert_eq!(blocked, json!({"error": "parent manual not found"}));

    // Restore returns the row to the tree exactly where it sat.
    let Json(restored) = restore_manual(
        State(state.clone()),
        axum::Extension(Caller {
            user: user.clone(),
            credential: Credential::Session {
                bearer: String::new(),
            },
        }),
        AxumPath(child.to_owned()),
    )
    .await
    .unwrap();
    assert_eq!(restored.parent_id, Some(parent.to_owned()));
    assert_eq!(restored.trashed_at, None);
    assert_eq!(context_place(&state, &user, child).await, before);
    let children = context_tree(&state, &user, parent).await;
    assert_eq!(children["children"][0]["manual_id"], json!(child));
    let error = restore_manual(
        State(state.clone()),
        axum::Extension(Caller {
            user: user.clone(),
            credential: Credential::Session {
                bearer: String::new(),
            },
        }),
        AxumPath(child.to_owned()),
    )
    .await
    .unwrap_err();
    assert_eq!(error.status, axum::http::StatusCode::NOT_FOUND);
}

#[tokio::test]
async fn write_manual_creates_new_manuals() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "create-manual-user").unwrap();
    let thread = create_test_thread(&state, &user).await;
    let input = input_record(&state, &user, &thread).await;
    let parent = "00000000-0000-4000-8000-0000000000f0";
    user_db(&state, &user, true, move |connection| {
        connection.execute(
            "INSERT INTO manuals(id,name,description,content) VALUES(?,'Handbook','Read when the handbook matters','handbook body')",
            [parent],
        )?;
        Ok(())
    })
    .await
    .unwrap();

    let created = tool_output(
        &state,
        &user,
        &thread,
        input,
        "write-create-child",
        "write_manual",
        json!({
            "action": "create",
            "name": "Release notes",
            "description": "Read when a release ships",
            "content": "# v1",
            "parent_id": parent,
        }),
    )
    .await;
    assert_eq!(created["name"], json!("Release notes"));
    assert_eq!(created["description"], json!("Read when a release ships"));
    assert_eq!(created["parent_id"], json!(parent));
    assert_eq!(created["trashed"], json!(false));
    assert_eq!(created["content_sha256"], json!(content_sha256("# v1")));
    let created_id = created["id"].as_str().unwrap().to_owned();
    assert!(Uuid::parse_str(&created_id).is_ok());
    let read = context_tree(&state, &user, parent).await;
    assert_eq!(
        read["children"],
        json!([{
            "manual_id": created_id,
            "name": "Release notes",
            "description": "Read when a release ships",
        }])
    );

    let top = tool_output(
        &state,
        &user,
        &thread,
        input,
        "write-create-top",
        "write_manual",
        json!({"action": "create", "name": "Scratch"}),
    )
    .await;
    assert_eq!(top["parent_id"], json!(null));
    assert_eq!(top["description"], json!(""));
    assert_eq!(top["content_sha256"], json!(content_sha256("")));
    let listed = tool_output(
        &state,
        &user,
        &thread,
        input,
        "write-create-list",
        "list_manuals",
        json!({}),
    )
    .await;
    let names: Vec<&str> = listed["manuals"]
        .as_array()
        .unwrap()
        .iter()
        .map(|manual| manual["name"].as_str().unwrap())
        .collect();
    assert!(names.contains(&"Scratch"));

    // Creation rejects missing name and unexpected fields (manual_id / expected_sha256 / edits).
    for (call_id, args) in [
        (
            "write-create-unnamed",
            json!({"action": "create", "description": "no title"}),
        ),
        (
            "write-create-with-id",
            json!({"action": "create", "name": "Bad", "manual_id": parent}),
        ),
        (
            "write-create-with-sha",
            json!({"action": "create", "name": "Bad", "expected_sha256": content_sha256("")}),
        ),
        (
            "write-create-with-edits",
            json!({"action": "create", "name": "Bad", "edits": []}),
        ),
    ] {
        let rejected =
            tool_output(&state, &user, &thread, input, call_id, "write_manual", args).await;
        assert!(
            rejected["error"]
                .as_str()
                .unwrap()
                .contains("write_manual arguments are invalid"),
            "{call_id}: unexpected output: {rejected}"
        );
    }

    // A hidden parent is no create target.
    let blocked = tool_output(
        &state,
        &user,
        &thread,
        input,
        "write-create-blocked",
        "write_manual",
        json!({"action": "trash", "manual_id": parent}),
    )
    .await;
    assert_eq!(blocked["trashed"], json!(true));
    let hidden = tool_output(
        &state,
        &user,
        &thread,
        input,
        "write-create-hidden",
        "write_manual",
        json!({"action": "create", "name": "Orphan", "parent_id": parent}),
    )
    .await;
    assert_eq!(hidden, json!({"error": "parent manual not found"}));
}

#[tokio::test]
async fn write_manual_refuses_a_locked_manual_and_points_at_its_children() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "locked-manual-user").unwrap();
    let thread = create_test_thread(&state, &user).await;
    let input = input_record(&state, &user, &thread).await;
    let manual = "00000000-0000-4000-8000-0000000000f0";
    let appendix = "00000000-0000-4000-8000-0000000000f1";
    user_db(&state, &user, true, move |connection| {
        connection.execute(
            "INSERT INTO manuals(id,name,description,content,locked) VALUES(?,'Handbook','Read when the handbook matters','handbook body',1)",
            [manual],
        )?;
        connection.execute(
            "INSERT INTO manuals(id,name,description,content,parent_id) VALUES(?,'Appendix','Read when the appendix matters','appendix body',?)",
            params![appendix, manual],
        )?;
        Ok(())
    })
    .await
    .unwrap();

    let handbook_sha = content_sha256("handbook body");
    for (index, arguments) in [
        json!({
            "action": "edit",
            "manual_id": manual,
            "expected_sha256": handbook_sha,
            "edits": [{"old_string": "body", "new_string": "edited"}],
        }),
        json!({
            "action": "replace",
            "manual_id": manual,
            "expected_sha256": handbook_sha,
            "content": "rewritten by a Thread",
        }),
        json!({"action": "update_meta", "manual_id": manual, "name": "Renamed by a Thread"}),
        json!({"action": "trash", "manual_id": manual}),
    ]
    .into_iter()
    .enumerate()
    {
        let refused = tool_output(
            &state,
            &user,
            &thread,
            input,
            &format!("write-locked-{index}"),
            "write_manual",
            arguments,
        )
        .await;
        let message = refused["error"].as_str().unwrap_or_default();
        assert!(message.contains(manual), "unexpected output: {refused}");
        assert!(message.contains("locked"), "unexpected output: {refused}");
        assert!(
            message.contains(&format!("load_manual {manual}")),
            "unexpected output: {refused}"
        );
        assert!(
            message.contains(&format!("parent_id {manual}")),
            "unexpected output: {refused}"
        );
    }
    let stored = user_db(&state, &user, false, move |connection| {
        connection
            .query_row(
                "SELECT name,content,trashed_at FROM manuals WHERE id=?",
                [manual],
                |row| {
                    Ok((
                        row.get::<_, String>(0)?,
                        row.get::<_, String>(1)?,
                        row.get::<_, Option<i64>>(2)?,
                    ))
                },
            )
            .map_err(Into::into)
    })
    .await
    .unwrap();
    assert_eq!(
        stored,
        ("Handbook".to_owned(), "handbook body".to_owned(), None)
    );

    let read = context_tree(&state, &user, manual).await;
    assert_eq!(read["locked"], json!(true));
    assert_eq!(read["children"][0]["manual_id"], appendix);

    let appendix_sha = content_sha256("appendix body");
    let edited = tool_output(
        &state,
        &user,
        &thread,
        input,
        "write-locked-child",
        "write_manual",
        json!({
            "action": "replace",
            "manual_id": appendix,
            "expected_sha256": appendix_sha,
            "content": "appendix v2",
        }),
    )
    .await;
    assert_eq!(edited["id"], appendix);
    assert_eq!(edited["description"], "Read when the appendix matters");
    let created = tool_output(
        &state,
        &user,
        &thread,
        input,
        "write-locked-grandchild",
        "write_manual",
        json!({"action": "create", "name": "Observations", "parent_id": manual}),
    )
    .await;
    assert_eq!(created["parent_id"], manual);
}

#[tokio::test]
async fn the_owner_locks_a_manual_from_the_page_and_keeps_editing_it() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "manual-lock-owner").unwrap();
    let thread = create_test_thread(&state, &user).await;
    let input = input_record(&state, &user, &thread).await;
    let manual = "00000000-0000-4000-8000-0000000000f2";
    user_db(&state, &user, true, move |connection| {
        connection.execute(
            "INSERT INTO manuals(id,name,description,content) VALUES(?,'Handbook','Read when the handbook matters','handbook body')",
            [manual],
        )?;
        Ok(())
    })
    .await
    .unwrap();
    let page = |locked: Option<bool>, description: Option<&str>, content: Option<&str>| {
        update_manual(
            State(state.clone()),
            axum::Extension(Caller {
                user: user.clone(),
                credential: Credential::Session {
                    bearer: String::new(),
                },
            }),
            AxumPath(manual.to_owned()),
            Json(UpdateManualInput {
                name: None,
                description: description.map(str::to_owned),
                content: content.map(str::to_owned),
                parent_id: None,
                locked,
            }),
        )
    };

    let locked = page(Some(true), None, None).await.unwrap().0;
    assert!(locked.locked);
    let refused = tool_output(
        &state,
        &user,
        &thread,
        input,
        "write-while-locked",
        "write_manual",
        json!({
            "action": "replace",
            "manual_id": manual,
            "expected_sha256": content_sha256("handbook body"),
            "content": "Thread edit",
        }),
    )
    .await;
    assert!(refused["error"].is_string(), "unexpected output: {refused}");

    let saved = page(None, Some("Read when revised"), Some("owner words"))
        .await
        .unwrap()
        .0;
    assert!(saved.locked);
    assert_eq!(saved.description, "Read when revised");
    assert_eq!(saved.content, "owner words");

    let unlocked = page(Some(false), None, None).await.unwrap().0;
    assert!(!unlocked.locked);
    let written = tool_output(
        &state,
        &user,
        &thread,
        input,
        "write-after-unlock",
        "write_manual",
        json!({
            "action": "replace",
            "manual_id": manual,
            "expected_sha256": content_sha256("owner words"),
            "content": "Thread note",
        }),
    )
    .await;
    assert_eq!(written["id"], manual);
    assert_eq!(
        written["content_sha256"],
        json!(content_sha256("Thread note"))
    );
}

#[tokio::test]
async fn write_manual_refuses_common_manuals_and_malformed_arguments() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "write-manual-common").unwrap();
    let thread = create_test_thread(&state, &user).await;
    let input = input_record(&state, &user, &thread).await;
    let common_id = common_manuals::root_summaries(common_manuals::SOURCE_LANGUAGE)[0]["manual_id"]
        .as_str()
        .unwrap()
        .to_owned();
    let output = tool_output(
        &state,
        &user,
        &thread,
        input,
        "write-common",
        "write_manual",
        json!({"action": "update_meta", "manual_id": common_id, "name": "Rewrite"}),
    )
    .await;
    assert!(
        output["error"].as_str().unwrap().contains("read-only"),
        "unexpected output: {output}"
    );
    let voice_write = tool_output(
        &state,
        &user,
        &thread,
        input,
        "write-common-voice",
        "write_manual",
        json!({"action": "trash", "manual_id": common_manuals::VOICE_MANUAL_ID}),
    )
    .await;
    assert!(
        voice_write["error"].as_str().unwrap().contains("read-only"),
        "unexpected output: {voice_write}"
    );
    let unknown = tool_output(
        &state,
        &user,
        &thread,
        input,
        "write-unknown-field",
        "write_manual",
        json!({"action": "update_meta", "manual_id": common_id, "body": "x"}),
    )
    .await;
    assert!(
        unknown["error"]
            .as_str()
            .unwrap()
            .contains("write_manual arguments are invalid")
    );
}

#[tokio::test]
async fn registry_tools_list_top_level_manuals_and_registered_workers() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "registry-tool-user").unwrap();
    let thread = create_test_thread(&state, &user).await;
    let input = input_record(&state, &user, &thread).await;
    let parent = "00000000-0000-4000-8000-0000000000b0";
    let child = "00000000-0000-4000-8000-0000000000b1";
    user_db(&state, &user, true, move |connection| {
        connection.execute(
            "INSERT INTO manuals(id,name,description,content) VALUES(?,?,?,?)",
            params![
                parent,
                "Skills",
                "Reusable worker skills",
                "top-secret parent content"
            ],
        )?;
        connection.execute(
            "INSERT INTO manuals(id,name,description,content,parent_id) VALUES(?,?,?,?,?)",
            params![
                child,
                "Bash skill",
                "Run bash",
                "worker_id = 'worker'; path = '/skill'",
                parent
            ],
        )?;
        connection.execute(
            "INSERT INTO workers(id,label,token_hash,created_at) VALUES('worker-z','Zulu','worker-z',1)",
            [],
        )?;
        connection.execute(
            "INSERT INTO workers(id,label,token_hash,created_at) VALUES('worker-a','Alpha','worker-a',1)",
            [],
        )?;
        Ok(())
    })
    .await
    .unwrap();
    let manuals = tool_output(
        &state,
        &user,
        &thread,
        input,
        "list-manuals",
        "list_manuals",
        json!({}),
    )
    .await;
    let mut expected_manuals = common_manuals::root_summaries(common_manuals::SOURCE_LANGUAGE);
    expected_manuals.push(json!({"manual_id":parent,"name":"Skills","description":"Reusable worker skills","source":"local"}));
    assert_eq!(manuals, json!({"manuals": expected_manuals}));
    let workers = tool_output(
        &state,
        &user,
        &thread,
        input,
        "list-workers",
        "cybion_list_workers",
        json!({}),
    )
    .await;
    assert_eq!(
        workers,
        json!({"workers":[{"worker_id":"worker-a","label":"Alpha","owner_user_id":"registry-tool-user","access":"owner","kind":"worker","status":"offline"},{"worker_id":"worker-z","label":"Zulu","owner_user_id":"registry-tool-user","access":"owner","kind":"worker","status":"offline"}]})
    );
}

async fn seed_delayed_call(state: &AppState, user: &User, thread: &ThreadView, seconds: u64) {
    let thread_id = thread.id.clone();
    user_db(state, user, false, move |connection| {
        insert_record(
            connection,
            &thread_id,
            "response_output",
            json!({
                "type":"function_call","id":"fc-delay","call_id":"delay-1","name":"bash",
                "arguments": json!({"worker_id":"00000000-0000-4000-8000-000000000051","summary":"inspect the Worker","command":"run-after-wait","delay_seconds":seconds}).to_string()
            }),
        );
        Ok(())
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn delayed_worker_calls_wait_in_the_controller_before_dispatch() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "delay-stream-user").unwrap();
    let thread = create_test_thread(&state, &user).await;
    let input = input_record(&state, &user, &thread).await;
    let worker_id = "00000000-0000-4000-8000-000000000051";
    user_db(&state, &user, false, move |connection| {
        connection.execute(
            "INSERT INTO workers(id,label,token_hash,created_at,last_seen_at,status) VALUES(?,'fixture',?,?,?,'online')",
            params![worker_id, hash_secret("fixture-token"), now(), now()],
        )?;
        Ok(())
    })
    .await
    .unwrap();
    let spec = AuditSpec {
        user: user.clone(),
        input_record_id: Some(input),
        thread_id: thread.id.clone(),
        request_kind: "inference".to_owned(),
        model: "fixture".to_owned(),
        reasoning_effort: Some("high".to_owned()),
        idx_head: input,
        idx_tail: input,
    };
    let audit_id = begin_reasoning_audit(&state, &spec).await.unwrap();
    let (tx, mut rx) = tokio::sync::mpsc::channel(16);
    let stream: ResponseStream =
        Box::pin(async_stream::stream! { while let Some(event) = rx.recv().await { yield event } });
    let task = tokio::spawn({
        let state = state.clone();
        async move { consume_response_events(&state, Some(&spec), Some(audit_id), stream).await }
    });
    tx.send(Ok(ResponseEvent::Created {
        response_id: Some("r".to_owned()),
    }))
    .await
    .unwrap();
    tx.send(Ok(ResponseEvent::OutputItemDone(
        ResponseItem::from_value(json!({
            "type":"function_call","id":"fc-delay","call_id":"delay-1","name":"bash",
            "arguments": json!({"worker_id":worker_id,"summary":"inspect the Worker","command":"run-after-wait","delay_seconds":86400}).to_string()
        }))
        .unwrap(),
    )))
    .await
    .unwrap();
    tx.send(Ok(completed("r", true))).await.unwrap();
    let result = tokio::time::timeout(Duration::from_secs(3), task)
        .await
        .expect("a delayed Worker call must not block the response stream")
        .unwrap()
        .unwrap();
    assert!(matches!(
        result.tool_calls.as_slice(),
        [PendingToolCall::WorkerDelayed {
            seconds: 86_400,
            ..
        }]
    ));
    let count: i64 = user_db(&state, &user, false, |connection| {
        connection
            .query_row("SELECT COUNT(*) FROM worker_calls", [], |row| row.get(0))
            .map_err(ApiError::from)
    })
    .await
    .unwrap();
    assert_eq!(
        count, 0,
        "a delayed call is not dispatched while the response streams"
    );
}

#[tokio::test]
async fn delayed_worker_call_dispatches_after_the_controller_wait() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "delay-settle-user").unwrap();
    let thread = create_test_thread(&state, &user).await;
    let input = input_record(&state, &user, &thread).await;
    let worker_id = "00000000-0000-4000-8000-000000000051";
    user_db(&state, &user, false, {
        let thread_id = thread.id.clone();
        move |connection| {
            connection.execute(
                "INSERT INTO workers(id,label,token_hash,created_at,last_seen_at,status) VALUES(?,'fixture',?,?,?,'online')",
                params![worker_id, hash_secret("fixture-token"), now(), now()],
            )?;
            insert_record(
                connection,
                &thread_id,
                "response_output",
                json!({
                    "type":"function_call","id":"fc-delay","call_id":"delay-1","name":"bash",
                    "arguments": json!({"worker_id":worker_id,"summary":"inspect the Worker","command":"run-after-wait","delay_seconds":1}).to_string()
                }),
            );
            Ok(())
        }
    })
    .await
    .unwrap();
    let start = now();
    let (_tx, mut cancellation) = tokio::sync::watch::channel(false);
    let task = tokio::spawn({
        let state = state.clone();
        let user = user.clone();
        let thread = thread.clone();
        async move { recovery::settle_tools(&state, &user, &thread, input, &mut cancellation).await }
    });
    let call_id = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            let id: Option<String> = user_db(&state, &user, false, |connection| {
                connection
                    .query_row("SELECT id FROM worker_calls LIMIT 1", [], |row| row.get(0))
                    .optional()
                    .map_err(ApiError::from)
            })
            .await
            .unwrap();
            if let Some(id) = id {
                break id;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("a delayed call must dispatch after the wait");
    let created_at: i64 = user_db(&state, &user, false, {
        let id = call_id.clone();
        move |connection| {
            connection
                .query_row(
                    "SELECT created_at FROM worker_calls WHERE id=?",
                    [id],
                    |row| row.get(0),
                )
                .map_err(ApiError::from)
        }
    })
    .await
    .unwrap();
    assert!(
        created_at - start >= 1,
        "the Worker call is created only after the controller wait"
    );
    user_db(&state, &user, false, move |c| {
        assert!(worker_protocol::claim(c, worker_id, None)?.is_some());
        Ok(())
    })
    .await
    .unwrap();
    let _ = worker_result(
        State(state.clone()),
        AxumPath((user.id.clone(), worker_id.to_owned(), call_id)),
        axum::Extension(user.clone()),
        Json(WorkerResultInput {
            result: json!({"stdout":"delayed-ok"}),
            failed: false,
            error: None,
        }),
    )
    .await
    .unwrap();
    tokio::time::timeout(Duration::from_secs(10), task)
        .await
        .expect("settlement must finish after the Worker result")
        .unwrap()
        .unwrap();
    let history = history_for(&state, &user, thread.id.clone(), 0)
        .await
        .unwrap();
    let output = history.iter().find(|r| r.kind == "tool_output").unwrap();
    assert_eq!(output.payload["call_id"], "delay-1");
    assert_eq!(
        serde_json::from_str::<Value>(output.payload["output"].as_str().unwrap()).unwrap(),
        json!({"stdout":"delayed-ok"})
    );
}

#[tokio::test]
async fn delayed_worker_calls_stop_when_the_thread_cancels() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "delay-cancel-user").unwrap();
    let thread = create_test_thread(&state, &user).await;
    let input = input_record(&state, &user, &thread).await;
    seed_delayed_call(&state, &user, &thread, 86_400).await;
    let (tx, mut cancellation) = tokio::sync::watch::channel(false);
    let cancel = async {
        tokio::time::sleep(Duration::from_millis(50)).await;
        tx.send(true).unwrap();
    };
    let result = tokio::time::timeout(Duration::from_secs(2), async {
        let (result, ()) = tokio::join!(
            recovery::settle_tools(&state, &user, &thread, input, &mut cancellation),
            cancel
        );
        result
    })
    .await
    .expect("a cancelled delay must stop promptly");
    assert!(result.unwrap_err().is_cancelled());
    let count: i64 = user_db(&state, &user, false, |connection| {
        connection
            .query_row("SELECT COUNT(*) FROM worker_calls", [], |row| row.get(0))
            .map_err(ApiError::from)
    })
    .await
    .unwrap();
    assert_eq!(
        count, 0,
        "a cancelled delay must not dispatch the Worker call"
    );
}

#[tokio::test]
async fn offline_worker_calls_are_answered_without_queueing_execution() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "offline-worker-user").unwrap();
    let thread = create_test_thread(&state, &user).await;
    let input = input_record(&state, &user, &thread).await;
    let workers = [
        (
            "00000000-0000-4000-8000-000000000091",
            "offline",
            Some(now()),
        ),
        (
            "00000000-0000-4000-8000-000000000092",
            "online",
            Some(now() - WORKER_ONLINE_SECONDS - 100),
        ),
        ("00000000-0000-4000-8000-000000000093", "offline", None),
    ];
    user_db(&state, &user, false, move |connection| {
        for (id, status, last_seen) in workers {
            connection.execute(
                "INSERT INTO workers(id,label,token_hash,created_at,status,last_seen_at) VALUES(?,'fixture',?,1,?,?)",
                params![id, id, status, last_seen],
            )?;
        }
        Ok(())
    }).await.unwrap();
    for (id, _, _) in workers {
        let tool = ResponseItem::from_value(json!({
            "type":"function_call", "id":format!("fc-{id}"), "call_id":id, "name":"bash",
            "arguments":json!({"worker_id":id,"summary":"inspect the Worker","command":"echo must-not-run"}).to_string()
        }))
        .unwrap();
        assert!(matches!(
            start_response_tool(&state, &user, &thread, input, &tool)
                .await
                .unwrap(),
            Some(PendingToolCall::Answered(_))
        ));
        let history = history_for(&state, &user, thread.id.clone(), 0)
            .await
            .unwrap();
        let output = history.last().unwrap();
        assert_eq!(output.payload["call_id"], id);
        assert_eq!(
            serde_json::from_str::<Value>(output.payload["output"].as_str().unwrap()).unwrap(),
            json!({"error":"selected Worker is offline"})
        );
    }
    let count: i64 = user_db(&state, &user, false, |connection| {
        connection
            .query_row("SELECT COUNT(*) FROM worker_calls", [], |row| row.get(0))
            .map_err(ApiError::from)
    })
    .await
    .unwrap();
    assert_eq!(count, 0);
}

#[tokio::test]
async fn inference_keeps_worker_tools_when_the_last_online_worker_disconnects() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "worker-tools-user").unwrap();
    let thread = create_test_thread(&state, &user).await;
    let input = input_record(&state, &user, &thread).await;
    let worker_id = "00000000-0000-4000-8000-000000000001";
    user_db(&state, &user, false, move |connection| {
        connection.execute(
            "INSERT INTO workers(id,label,token_hash,created_at,status,last_seen_at) VALUES(?,'Laptop',?,1,'online',?)",
            params![worker_id, worker_id, now()],
        )?;
        Ok(())
    }).await.unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server_state = state.clone();
    let server_user = user.clone();
    let server = tokio::spawn(async move {
        let mut requests = Vec::new();
        for index in 0..2 {
            let (mut socket, _) = listener.accept().await.unwrap();
            requests.push(read_json_request(&mut socket).await);
            user_db(&server_state, &server_user, false, |connection| {
                connection.execute(
                    "UPDATE workers SET status='offline',last_seen_at=NULL,resource_json='{}'",
                    [],
                )?;
                Ok(())
            })
            .await
            .unwrap();
            let body = json!({
                "id":format!("r{index}"), "end_turn":index == 1,
                "output":[{"type":"message","id":format!("m{index}"),"role":"assistant","content":[{"type":"output_text","text":"done"}]}]
            }).to_string();
            socket.write_all(format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()
            ).as_bytes()).await.unwrap();
        }
        requests
    });
    let upstream = Upstream {
        name: "fixture".to_owned(),
        base_url: format!("http://{address}"),
        api_key: "fixture".to_owned(),
    };
    let (_tx, mut rx) = watch::channel(false);
    tokio::time::timeout(
        Duration::from_secs(5),
        request_agent(&state, &user, &thread, &upstream, input, &mut rx),
    )
    .await
    .unwrap()
    .unwrap();
    let requests = server.await.unwrap();
    assert_eq!(requests[0]["tools"].as_array().unwrap().len(), 22);
    let names = requests[0]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|tool| tool["name"].as_str())
        .collect::<Vec<_>>();
    assert!(names.contains(&"bash"));
    assert!(!names.contains(&"normai_image_generation"));
    for key in ["tools", "tool_choice"] {
        assert_eq!(
            serde_json::to_vec(&requests[0][key]).unwrap(),
            serde_json::to_vec(&requests[1][key]).unwrap()
        );
    }
}

#[tokio::test]
async fn inference_injects_web_search_and_the_configured_image_tool() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "tool-switch-user").unwrap();
    let thread = create_test_thread(&state, &user).await;
    set_thread_image_generation_model(&state, &user, &thread.id, "gpt-image-2").await;
    let worker_id = "00000000-0000-4000-8000-000000000001";
    user_db(&state, &user, false, move |connection| {
        connection.execute(
            "INSERT INTO workers(id,label,token_hash,created_at,status,last_seen_at) VALUES(?,'Laptop',?,1,'online',?)",
            params![worker_id, worker_id, now()],
        )?;
        Ok(())
    })
    .await
    .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let mut requests = Vec::new();
        for index in 0..1 {
            let (mut socket, _) = listener.accept().await.unwrap();
            requests.push(read_json_request(&mut socket).await);
            let body = json!({
                "id":format!("r{index}"), "end_turn":true,
                "output":[{"type":"message","id":format!("m{index}"),"role":"assistant","content":[{"type":"output_text","text":"done"}]}]
            }).to_string();
            socket.write_all(format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()
            ).as_bytes()).await.unwrap();
        }
        requests
    });
    let upstream = Upstream {
        name: "fixture".to_owned(),
        base_url: format!("http://{address}"),
        api_key: "fixture".to_owned(),
    };
    let input = input_record(&state, &user, &thread).await;
    let (_tx, mut rx) = tokio::sync::watch::channel(false);
    tokio::time::timeout(
        Duration::from_secs(5),
        request_agent(&state, &user, &thread, &upstream, input, &mut rx),
    )
    .await
    .unwrap()
    .unwrap();
    let requests = server.await.unwrap();
    let names = |request: &Value| {
        request["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|tool| tool["name"].as_str().map(str::to_owned))
            .collect::<Vec<_>>()
    };
    assert_eq!(
        names(&requests[0]),
        [
            "list_manuals",
            "cybion_list_workers",
            "load_manual",
            "unload_manual",
            "write_manual",
            "cybion_list_ultimate_machines",
            "cybion_get_ultimate_machine",
            "cybion_set_ultimate_machine",
            "cybion_delete_ultimate_machine",
            "add_notes",
            "cross_out_notes",
            "create_thread_token",
            "block_thread",
            "compact_context",
            "create_thread",
            "cybion_list_thread_presets",
            "list_thread_tree",
            "wait_for_thread",
            "control_thread",
            "bash",
            "view_image",
            "normai_web_search",
            "normai_image_generation"
        ]
    );
    let web_search = requests[0]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["name"] == "normai_web_search")
        .unwrap();
    assert_eq!(web_search["type"], "function");
    assert_eq!(web_search["parameters"]["required"], json!(["query"]));
    let image = requests[0]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|tool| tool["name"] == "normai_image_generation")
        .unwrap();
    assert_eq!(image["type"], "function");
    assert_eq!(image["parameters"]["required"], json!(["prompt"]));
    for request in &requests {
        assert_eq!(request["tool_choice"], "auto");
    }
}

#[tokio::test]
async fn inference_offers_the_image_tool_only_with_a_configured_image_model() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "image-tool-switch-user").unwrap();
    let thread = create_test_thread(&state, &user).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let mut requests = Vec::new();
        for index in 0..3 {
            let (mut socket, _) = listener.accept().await.unwrap();
            requests.push(read_json_request(&mut socket).await);
            let body = json!({
                "id":format!("r{index}"), "end_turn":true,
                "output":[{"type":"message","id":format!("m{index}"),"role":"assistant","content":[{"type":"output_text","text":"done"}]}]
            }).to_string();
            socket.write_all(format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()
            ).as_bytes()).await.unwrap();
        }
        requests
    });
    let upstream = Upstream {
        name: "fixture".to_owned(),
        base_url: format!("http://{address}"),
        api_key: "fixture".to_owned(),
    };
    let names = |request: &Value| {
        request["tools"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|tool| tool["name"].as_str().map(str::to_owned))
            .collect::<Vec<_>>()
    };
    // Without a configuration the tool stays out of the request.
    let input = input_record(&state, &user, &thread).await;
    let (_tx, mut rx) = tokio::sync::watch::channel(false);
    tokio::time::timeout(
        Duration::from_secs(5),
        request_agent(&state, &user, &thread, &upstream, input, &mut rx),
    )
    .await
    .unwrap()
    .unwrap();
    // Configuring an image model on the Thread turns the tool on.
    set_thread_image_generation_model(&state, &user, &thread.id, "gpt-image-2").await;
    let thread = read_thread_for(&state, &user, thread.id.clone())
        .await
        .unwrap();
    let input = input_record(&state, &user, &thread).await;
    let (_tx, mut rx) = tokio::sync::watch::channel(false);
    tokio::time::timeout(
        Duration::from_secs(5),
        request_agent(&state, &user, &thread, &upstream, input, &mut rx),
    )
    .await
    .unwrap()
    .unwrap();
    // Clearing the Thread image model turns it off again.
    set_thread_image_generation_model(&state, &user, &thread.id, "").await;
    let thread = read_thread_for(&state, &user, thread.id.clone())
        .await
        .unwrap();
    let input = input_record(&state, &user, &thread).await;
    let (_tx, mut rx) = tokio::sync::watch::channel(false);
    tokio::time::timeout(
        Duration::from_secs(5),
        request_agent(&state, &user, &thread, &upstream, input, &mut rx),
    )
    .await
    .unwrap()
    .unwrap();
    let requests = server.await.unwrap();
    assert!(
        !names(&requests[0])
            .iter()
            .any(|name| name == "normai_image_generation")
    );
    assert!(
        names(&requests[1])
            .iter()
            .any(|name| name == "normai_image_generation")
    );
    assert!(
        !names(&requests[2])
            .iter()
            .any(|name| name == "normai_image_generation")
    );
}

#[tokio::test]
async fn failed_and_cancelled_worker_results_are_returned_for_continuation() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "failed-worker-user").unwrap();
    let thread = create_test_thread(&state, &user).await;
    let input = input_record(&state, &user, &thread).await;
    let worker_id = "00000000-0000-4000-8000-000000000003";
    let thread_id = thread.id.clone();
    let fixture_thread = thread_id.clone();
    user_db(&state, &user, false, move |connection| {
        connection.execute(
            "INSERT INTO workers(id,label,token_hash,created_at,status) VALUES(?,'fixture',?,?, 'online')",
            params![worker_id, hash_secret("fixture-token"), now()],
        )?;
        connection.execute(
            "INSERT INTO worker_calls(
                id,responses_call_id,worker_id,thread_id,input_record_id,name,arguments_json,status,
                result_json,created_at,error
             ) VALUES(?,?,?,?,?,?,?,?,?,?,?)",
            params![
                "failed-call",
                "responses-call",
                worker_id,
                &fixture_thread,
                input,
                "bash",
                r#"{"worker_id":"worker","command":"false"}"#,
                "failed",
                r#"{"error":"command exited with status 1"}"#,
                now(),
                "command exited with status 1",
            ],
        )?;
        Ok(())
    })
    .await
    .unwrap();

    let (_tx, mut cancellation) = watch::channel(false);
    let (result, output_record_id) =
        wait_worker_result(&state, &user, "failed-call", &mut cancellation)
            .await
            .unwrap();
    assert_eq!(result["error"], "command exited with status 1");
    assert!(output_record_id.is_none());
    let fixture_thread = thread_id.clone();
    user_db(&state, &user, false, move |connection| {
        connection.execute(
            "INSERT INTO worker_calls(id,worker_id,thread_id,input_record_id,name,arguments_json,status,created_at,error)
             VALUES('cancelled-call',?1,?2,?3,'bash','{}','cancelled',?4,'request superseded by a newer input')",
            params![worker_id, fixture_thread, input, now()],
        )?;
        Ok(())
    })
    .await
    .unwrap();
    let (result, output_record_id) =
        wait_worker_result(&state, &user, "cancelled-call", &mut cancellation)
            .await
            .unwrap();
    assert_eq!(result["error"], "request superseded by a newer input");
    assert!(output_record_id.is_none());
}

#[tokio::test]
async fn additive_schema_upgrade_preserves_existing_history() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "migration-user").unwrap();
    let thread = create_test_thread(&state, &user).await;
    let input = input_record(&state, &user, &thread).await;
    user_db(&state, &user, false, move |connection| {
        schema_tests::remove_sharing_fixture(connection);
        connection.execute_batch("DROP TABLE response_states; ALTER TABLE worker_calls DROP COLUMN responses_output_type; PRAGMA user_version=21;")?;
        ensure_user_schema(connection)?;
        let id: i64 = connection.query_row("SELECT id FROM history_records", [], |row| row.get(0))?;
        assert_eq!(id, input);
        Ok(())
    }).await.unwrap();
}

#[tokio::test]
async fn superseded_worker_callback_is_stored_once_outside_the_protocol_context() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "late-worker-user").unwrap();
    let thread = create_test_thread(&state, &user).await;
    let first = input_record(&state, &user, &thread).await;
    let worker_id = "00000000-0000-4000-8000-000000000002";
    user_db(&state, &user, false, move |connection| {
        connection.execute(
            "INSERT INTO workers(id,label,token_hash,created_at,last_seen_at,status) VALUES(?,'fixture',?,?,?,'online')",
            params![worker_id, hash_secret("fixture-token"), now(), now()],
        )?;
        Ok(())
    }).await.unwrap();
    let call_id = enqueue_worker_call(
        &state,
        &user,
        worker_id,
        &thread.id,
        first,
        "old-call".to_owned(),
        "function_call_output".to_owned(),
        "bash".to_owned(),
        json!({"worker_id":worker_id,"summary":"inspect the Worker","command":"pwd"}),
    )
    .await
    .unwrap();
    user_db(&state, &user, false, move |c| {
        assert!(worker_protocol::claim(c, worker_id, None)?.is_some());
        Ok(())
    })
    .await
    .unwrap();
    let second = input_record(&state, &user, &thread).await;
    cancel_worker_call(&state, &user, &call_id).await;
    for _ in 0..2 {
        let _ = worker_result(
            State(state.clone()),
            AxumPath((user.id.clone(), worker_id.to_owned(), call_id.clone())),
            axum::Extension(user.clone()),
            Json(WorkerResultInput {
                result: json!({"stdout":"late result"}),
                failed: false,
                error: None,
            }),
        )
        .await
        .unwrap();
    }
    let history = history_for(&state, &user, thread.id.clone(), 0)
        .await
        .unwrap();
    assert_eq!(history.len(), 3);
    assert_eq!(history[2].kind, "activity");
    assert_eq!(history[2].payload["call_id"], "old-call");
    assert!(
        history[2].payload["output"]
            .as_str()
            .unwrap()
            .contains("late result")
    );
    let data_dir = state.data_dir.clone();
    user_db(&state, &user, false, move |connection| {
        let (status, output_id): (String, i64) = connection.query_row(
            "SELECT status,output_record_id FROM worker_calls WHERE id=?",
            [call_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        assert_eq!(status, "cancelled");
        assert_eq!(output_id, history[2].id);
        let manual = compile_thread_context(connection, &data_dir, &thread.id, second)?;
        assert_eq!(manual.record_ids, [first, second]);
        assert!(
            manual
                .items
                .iter()
                .all(|item| item.get("call_id").is_none())
        );
        Ok(())
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn thread_titles_replay_the_thread_context_and_leave_reasoning_headroom() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "title-generation-user").unwrap();
    insert_upstream(&state, &user, "fixture", "http://127.0.0.1:9/v1").await;
    let thread = create_thread_for(
        &state,
        &user,
        CreateThreadInput {
            search_model: None,
            preset: None,
            budget_usd_nanos: None,
            title: None,
            external_ref: None,
            model: Some("test-model".to_owned()),
            reasoning_effort: None,
            service_tier_fast: None,
            initial_manual_ids: None,
            context_budget_tokens: None,
            minimal_mode: None,
            workspace_control: None,
            image_generation_model: None,
            max_loaded_manuals: None,
            audio_transcription_model: None,
        },
        ThreadOrigin::Web,
    )
    .await
    .unwrap();
    user_db(&state, &user, false, {
        let thread_id = thread.id.clone();
        move |connection| {
            insert_record(
                connection,
                &thread_id,
                "input",
                json!({"role": "user", "content": "fix the flaky title generation"}),
            );
            Ok(insert_record(
                connection,
                &thread_id,
                "activity",
                json!({"type": "thread_control", "action": "continue"}),
            ))
        }
    })
    .await
    .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let request = read_json_request(&mut socket).await;
        let body = json!({"id":"r1","end_turn":true,"output":[{"id":"m1","type":"message","role":"assistant","phase":"final_answer","content":[{"type":"output_text","text":"Flaky Thread Titles"}]}]}).to_string();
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
        request
    });
    insert_upstream(&state, &user, "fixture", &format!("http://{address}")).await;
    let thread = read_thread_for(&state, &user, thread.id).await.unwrap();
    let named = maybe_name_thread(&state, &user, &thread).await;
    assert_eq!(named.title, "Flaky Thread Titles");
    let request = server.await.unwrap();
    assert!(request.get("max_output_tokens").is_none());
    let input = request["input"].as_array().unwrap();
    assert_eq!(
        input[0]["content"], "fix the flaky title generation",
        "title requests must start with the replayed conversation: {request}"
    );
    let instruction = input.last().unwrap();
    assert_eq!(instruction["role"], "user");
    assert!(
        instruction["content"]
            .as_str()
            .unwrap()
            .contains("concise title"),
        "the title instruction must close the request: {request}"
    );
    assert!(
        input
            .iter()
            .any(|item| item["content"] == "fix the flaky title generation"),
        "the title request must replay the thread context: {request}"
    );
    let stored: String = user_db(&state, &user, false, {
        let thread_id = thread.id.clone();
        move |connection| {
            Ok(connection.query_row(
                "SELECT title FROM threads WHERE id=?",
                [&thread_id],
                |row| row.get(0),
            )?)
        }
    })
    .await
    .unwrap();
    assert_eq!(stored, "Flaky Thread Titles");
}

#[tokio::test]
async fn manual_title_generation_replays_the_thread_context_and_overwrites_the_title() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "manual-title-user").unwrap();
    let thread = create_test_thread(&state, &user).await;
    user_db(&state, &user, false, {
        let thread_id = thread.id.clone();
        move |connection| {
            insert_record(
                connection,
                &thread_id,
                "input",
                json!({"role": "user", "content": "first question"}),
            );
            insert_record(
                connection,
                &thread_id,
                "response_output",
                json!({"type": "message", "id": "m1", "role": "assistant", "content": [{"type": "output_text", "text": "first answer"}]}),
            );
            Ok(insert_record(
                connection,
                &thread_id,
                "input",
                json!({"role": "user", "content": "second question"}),
            ))
        }
    })
    .await
    .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let request = read_json_request(&mut socket).await;
        let body = json!({"id":"r1","end_turn":true,"output":[{"id":"m2","type":"message","role":"assistant","phase":"final_answer","content":[{"type":"output_text","text":"Manual Title"}]}]}).to_string();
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
        request
    });
    insert_upstream(&state, &user, "fixture", &format!("http://{address}")).await;
    let titled = generate_thread_title_for(&state, &user, thread.id.clone())
        .await
        .unwrap();
    assert_eq!(titled.title, "Manual Title");
    let request = server.await.unwrap();
    let input = request["input"].as_array().unwrap();
    assert_eq!(
        input[0]["content"], "first question",
        "title requests must start with the replayed conversation: {request}"
    );
    assert!(
        input.iter().any(|item| item["content"] == "first question")
            && input
                .iter()
                .any(|item| item["content"] == "second question"),
        "title requests must replay the whole conversation: {request}"
    );
    let instruction = input.last().unwrap();
    assert_eq!(instruction["role"], "user");
    assert!(
        instruction["content"]
            .as_str()
            .unwrap()
            .contains("concise title"),
        "the title instruction must close the request: {request}"
    );
    assert!(request.get("max_output_tokens").is_none());
    let stored: String = user_db(&state, &user, false, {
        let thread_id = thread.id.clone();
        move |connection| {
            Ok(connection.query_row(
                "SELECT title FROM threads WHERE id=?",
                [&thread_id],
                |row| row.get(0),
            )?)
        }
    })
    .await
    .unwrap();
    assert_eq!(stored, "Manual Title");
}

#[test]
fn replayed_tool_calls_regroup_before_their_outputs_within_a_thinking_turn() {
    let items = vec![
        json!({"type":"reasoning","id":"rs-1","summary":[],"content":[{"type":"reasoning_text","text":"plan"}]}),
        json!({"type":"message","id":"msg-1","role":"assistant","phase":"commentary","content":[{"type":"output_text","text":"reading"}]}),
        json!({"type":"function_call","id":"fc-1","name":"browser_control","call_id":"call-a","arguments":"{\"action\":\"html\"}"}),
        json!({"type":"function_call_output","call_id":"call-a","output":"{\"error\":\"unsupported browser action: html\"}"}),
        json!({"type":"function_call","id":"fc-2","name":"bash","call_id":"call-b","arguments":"{\"command\":\"curl\"}"}),
        json!({"type":"function_call_output","call_id":"call-b","output":"{\"stdout\":\"ok\"}"}),
    ];
    let replay = replayable_context_items(items);
    assert_eq!(replay[0]["type"], "reasoning");
    assert_eq!(replay[1]["type"], "message");
    assert_eq!(replay.len(), 6);
    let position = |call_id: &str, output: bool| {
        replay
            .iter()
            .position(|item| {
                item["call_id"] == call_id
                    && matches!(tool_pair(item), Some((_, item_output)) if item_output == output)
            })
            .unwrap()
    };
    assert!(position("call-a", false) < position("call-b", false));
    assert!(
        position("call-b", false) < position("call-a", true),
        "a call must move before outputs that settled while its response streamed"
    );
    assert!(position("call-a", true) < position("call-b", true));
}

#[test]
fn replayed_tool_items_stay_paired_with_outputs_after_the_call() {
    let items = vec![
        json!({"type":"reasoning","id":"rs-1","summary":[]}),
        json!({"type":"function_call","id":"fc-1","name":"bash","call_id":"call-a","arguments":"{}"}),
        json!({"type":"function_call_output","call_id":"call-a","output":"{}"}),
        json!({"type":"function_call","id":"fc-orphan","name":"bash","call_id":"call-b","arguments":"{}"}),
        json!({"type":"function_call_output","call_id":"call-c","output":"{}"}),
        json!({"type":"function_call","id":"fc-dup-1","name":"bash","call_id":"call-d","arguments":"{}"}),
        json!({"type":"function_call","id":"fc-dup-2","name":"bash","call_id":"call-d","arguments":"{}"}),
        json!({"type":"function_call_output","call_id":"call-d","output":"{}"}),
    ];
    let replay = replayable_context_items(items);
    for (index, item) in replay.iter().enumerate() {
        let Some((_, false)) = tool_pair(item) else {
            continue;
        };
        let id = item["call_id"].as_str().unwrap();
        let outputs = replay
            .iter()
            .enumerate()
            .filter(|(_, other)| {
                matches!(tool_pair(other), Some((_, true))) && other["call_id"] == id
            })
            .map(|(output_index, _)| output_index)
            .collect::<Vec<_>>();
        assert_eq!(
            outputs.len(),
            1,
            "each kept call must pair with exactly one output"
        );
        assert!(outputs[0] > index, "every output must stay after its call");
    }
    assert!(
        !replay.iter().any(|item| matches!(
            item["call_id"].as_str(),
            Some("call-b" | "call-c" | "call-d")
        )),
        "orphaned and duplicated tool pairs must stay dropped"
    );
}

#[test]
fn replayed_tool_calls_without_reasoning_group_before_their_outputs() {
    let items = vec![
        json!({"role":"user","content":"hello"}),
        json!({"type":"message","id":"msg-1","role":"assistant","content":[{"type":"output_text","text":"working"}]}),
        json!({"type":"function_call","id":"fc-1","name":"bash","call_id":"call-a","arguments":"{}"}),
        json!({"type":"function_call_output","call_id":"call-a","output":"{}"}),
        json!({"type":"function_call","id":"fc-2","name":"bash","call_id":"call-b","arguments":"{}"}),
        json!({"type":"function_call_output","call_id":"call-b","output":"{}"}),
    ];
    let replay = replayable_context_items(items);
    let call_ids = replay
        .iter()
        .map(|item| item["call_id"].as_str().unwrap_or_default().to_owned())
        .collect::<Vec<_>>();
    assert_eq!(
        call_ids,
        vec!["", "", "call-a", "call-b", "call-a", "call-b"]
    );
}

#[test]
fn replayed_tool_calls_move_messages_out_of_the_pending_batch() {
    // A message can stream between a call and its still-running output while
    // the response that made the call is streaming. Strict Responses
    // validators (DeepSeek) reject any request that carries a non-output item
    // while a call is unanswered, naming that call, so the message must move
    // ahead of the call batch.
    let items = vec![
        json!({"role":"user","content":"hello"}),
        json!({"type":"function_call","id":"fc-1","name":"bash","call_id":"call-a","arguments":"{}"}),
        json!({"type":"message","id":"msg-1","role":"assistant","content":[{"type":"output_text","text":"next"}]}),
        json!({"type":"function_call","id":"fc-2","name":"bash","call_id":"call-b","arguments":"{}"}),
        json!({"type":"function_call_output","call_id":"call-a","output":"{}"}),
        json!({"type":"function_call_output","call_id":"call-b","output":"{}"}),
    ];
    let replay = replayable_context_items(items);
    let call_ids = replay
        .iter()
        .map(|item| item["call_id"].as_str().unwrap_or_default().to_owned())
        .collect::<Vec<_>>();
    assert_eq!(
        call_ids,
        vec!["", "", "call-a", "call-b", "call-a", "call-b"]
    );
}

async fn start_and_run_deferred_tool(
    state: &AppState,
    user: &User,
    thread: &ThreadView,
    input: i64,
    tool: &ResponseItem,
) -> i64 {
    let call = match start_response_tool(state, user, thread, input, tool)
        .await
        .unwrap()
    {
        Some(PendingToolCall::ControllerDeferred(call)) => call,
        _ => panic!("expected deferred controller tool"),
    };
    let (_tx, mut rx) = tokio::sync::watch::channel(false);
    run_deferred_controller_tool(state, user, thread, input, call, &mut rx)
        .await
        .unwrap()
}

#[tokio::test]
async fn image_generation_calls_the_upstream_image_endpoint_and_attaches_the_image() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "image-generation-user").unwrap();
    let thread = create_test_thread(&state, &user).await;
    let input = input_record(&state, &user, &thread).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let (headers, request) = read_http_request(&mut socket).await;
        let body = json!({"data":[{"b64_json":"iVBORw0KGgo=","revised_prompt":"A red circle."}]})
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
        (headers, request)
    });
    insert_upstream(&state, &user, "images", &format!("http://{address}")).await;
    set_thread_image_generation_model(&state, &user, &thread.id, "gpt-image-2").await;
    let thread = read_thread_for(&state, &user, thread.id).await.unwrap();
    let tool = ResponseItem::from_value(json!({
        "type":"function_call",
        "id":"fc-image",
        "call_id":"call-image",
        "name":"normai_image_generation",
        "arguments": json!({"prompt":"A red circle on a white background."}).to_string()
    }))
    .unwrap();
    start_and_run_deferred_tool(&state, &user, &thread, input, &tool).await;
    let (headers, request) = server.await.unwrap();
    assert!(
        headers
            .lines()
            .any(|line| line.eq_ignore_ascii_case("authorization: Bearer sk-fixture"))
    );
    let expected_user_agent = format!("user-agent: cybion/{}", env!("CARGO_PKG_VERSION"));
    assert!(
        headers
            .lines()
            .any(|line| line.eq_ignore_ascii_case(&expected_user_agent))
    );
    assert!(
        headers
            .lines()
            .any(|line| line.eq_ignore_ascii_case("originator: cybion"))
    );
    assert_eq!(
        request,
        json!({"model":"gpt-image-2","prompt":"A red circle on a white background."})
    );
    let history = history_for(&state, &user, thread.id.clone(), 0)
        .await
        .unwrap();
    let output = &history[history.len() - 2];
    assert_eq!(output.kind, "tool_output");
    assert_eq!(output.payload["type"], "function_call_output");
    assert_eq!(output.payload["call_id"], "call-image");
    assert_eq!(
        serde_json::from_str::<Value>(output.payload["output"].as_str().unwrap()).unwrap(),
        json!({"status":"completed","revised_prompt":"A red circle."})
    );
    let image = &history[history.len() - 1];
    assert_eq!(image.kind, "tool_output");
    assert_eq!(image.payload["type"], "image_generation_call");
    assert_eq!(image.payload["status"], "completed");
    assert_eq!(image.payload["result"], "iVBORw0KGgo=");
    assert_eq!(image.payload["output_format"], "png");
    // Stored records reference the object store; the read projections inline it.
    let stored: Vec<String> = user_db(&state, &user, false, {
        let thread_id = thread.id.clone();
        move |connection| {
            let mut statement = connection.prepare(
                "SELECT payload FROM history_records WHERE thread_id=? AND kind='tool_output' ORDER BY id",
            )?;
            let rows = statement.query_map([&thread_id], |row| row.get::<_, String>(0))?;
            Ok(rows.collect::<std::result::Result<Vec<_>, _>>()?)
        }
    })
    .await
    .unwrap();
    let stored_image: Value = serde_json::from_str(stored.last().unwrap()).unwrap();
    assert!(stored_image.get("result").is_none());
    assert_eq!(stored_image["output_format"], "png");
    let reference = stored_image["result_ref"].as_str().unwrap().to_owned();
    assert_eq!(reference.len(), 64);
    let object = std::fs::read(
        state
            .data_dir
            .join("objects")
            .join(&reference[..2])
            .join(&reference),
    )
    .unwrap();
    assert_eq!(encode_base64(&object), "iVBORw0KGgo=");
    // The settled call and its image replay together as one turn.
    let items = vec![tool.value(), output.payload.clone(), image.payload.clone()];
    assert_eq!(replayable_context_items(items).len(), 3);
}

#[tokio::test]
async fn image_generation_without_a_configured_model_is_answered_to_the_model() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "image-generation-disabled-user").unwrap();
    let thread = create_test_thread(&state, &user).await;
    let input = input_record(&state, &user, &thread).await;
    // No upstream fixture: a disabled model must be answered without any
    // image request leaving the controller (the thread upstream is
    // unreachable, so an attempted call would surface a different error).
    let tool = ResponseItem::from_value(json!({
        "type":"function_call",
        "id":"fc-image",
        "call_id":"call-image",
        "name":"normai_image_generation",
        "arguments": json!({"prompt":"A red circle."}).to_string()
    }))
    .unwrap();
    start_and_run_deferred_tool(&state, &user, &thread, input, &tool).await;
    let history = history_for(&state, &user, thread.id.clone(), 0)
        .await
        .unwrap();
    let output = history.last().unwrap();
    assert_eq!(output.payload["type"], "function_call_output");
    assert_eq!(
        serde_json::from_str::<Value>(output.payload["output"].as_str().unwrap()).unwrap(),
        json!({"error":"image generation is disabled for this thread"})
    );
}

#[tokio::test]
async fn image_generation_failures_are_answered_to_the_model() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "image-generation-failure-user").unwrap();
    let thread = create_test_thread(&state, &user).await;
    let input = input_record(&state, &user, &thread).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let mut requests = Vec::new();
        for (status, body) in [
            (
                "400 Bad Request",
                "{\"error\":{\"message\":\"model_not_priced\"}}",
            ),
            (
                "502 Bad Gateway",
                "{\"error\":{\"message\":\"image generation failed\"}}",
            ),
        ] {
            let (mut socket, _) = listener.accept().await.unwrap();
            requests.push(read_json_request(&mut socket).await);
            socket
                .write_all(
                    format!(
                        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                    .as_bytes(),
                )
                .await
                .unwrap();
        }
        requests
    });
    insert_upstream(&state, &user, "images", &format!("http://{address}")).await;
    set_thread_image_generation_model(&state, &user, &thread.id, "gpt-image-2").await;
    let thread = read_thread_for(&state, &user, thread.id).await.unwrap();
    for (call_id, expected) in [
        ("call-rejected", "image generation was rejected (HTTP 400)"),
        (
            "call-unavailable",
            "image generation is temporarily unavailable (HTTP 502)",
        ),
    ] {
        let tool = ResponseItem::from_value(json!({
            "type":"function_call",
            "id": format!("fc-{call_id}"),
            "call_id": call_id,
            "name": "normai_image_generation",
            "arguments": json!({"prompt":"A red circle."}).to_string()
        }))
        .unwrap();
        start_and_run_deferred_tool(&state, &user, &thread, input, &tool).await;
        let history = history_for(&state, &user, thread.id.clone(), 0)
            .await
            .unwrap();
        let output = history.last().unwrap();
        assert_eq!(output.payload["type"], "function_call_output");
        assert_eq!(output.payload["call_id"], call_id);
        assert_eq!(
            serde_json::from_str::<Value>(output.payload["output"].as_str().unwrap()).unwrap(),
            json!({"error": expected})
        );
    }
    let requests = server.await.unwrap();
    assert_eq!(requests.len(), 2);
    assert_eq!(
        requests[0],
        json!({"model":"gpt-image-2","prompt":"A red circle."})
    );
}

#[tokio::test]
async fn image_generation_arguments_are_validated_before_the_image_request() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "image-generation-argument-user").unwrap();
    let thread = create_test_thread(&state, &user).await;
    let input = input_record(&state, &user, &thread).await;
    for (call_id, arguments, expected) in [
        (
            "call-missing",
            json!({}),
            "normai_image_generation arguments must contain a prompt",
        ),
        (
            "call-empty",
            json!({"prompt":"   "}),
            "normai_image_generation prompt must not be empty",
        ),
    ] {
        let tool = ResponseItem::from_value(json!({
            "type":"function_call",
            "id": format!("fc-{call_id}"),
            "call_id": call_id,
            "name": "normai_image_generation",
            "arguments": arguments.to_string()
        }))
        .unwrap();
        start_and_run_deferred_tool(&state, &user, &thread, input, &tool).await;
        let history = history_for(&state, &user, thread.id.clone(), 0)
            .await
            .unwrap();
        let output = history.last().unwrap();
        assert_eq!(output.payload["type"], "function_call_output");
        let value: Value =
            serde_json::from_str(output.payload["output"].as_str().unwrap()).unwrap();
        assert!(
            value["error"].as_str().unwrap().contains(expected),
            "{value}"
        );
    }
}

#[tokio::test]
async fn image_generation_forwards_reference_images_from_the_input() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "image-generation-reference-user").unwrap();
    let thread = create_test_thread(&state, &user).await;
    let input = input_record_with_images(
        &state,
        &user,
        &thread,
        &["data:image/png;base64,AAAA", "data:image/jpeg;base64,BBBB"],
    )
    .await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let (_headers, request) = read_http_request(&mut socket).await;
        let body = json!({"data":[{"b64_json":"iVBORw0KGgo="}]}).to_string();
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
        request
    });
    insert_upstream(&state, &user, "images", &format!("http://{address}")).await;
    set_thread_image_generation_model(&state, &user, &thread.id, "gpt-image-2").await;
    let thread = read_thread_for(&state, &user, thread.id).await.unwrap();
    let tool = ResponseItem::from_value(json!({
        "type":"function_call",
        "id":"fc-image",
        "call_id":"call-image",
        "name":"normai_image_generation",
        "arguments": json!({"prompt":"A watercolor variant.","reference_images":[1,2]}).to_string()
    }))
    .unwrap();
    start_and_run_deferred_tool(&state, &user, &thread, input, &tool).await;
    let request = server.await.unwrap();
    assert_eq!(
        request,
        json!({
            "model":"gpt-image-2",
            "prompt":"A watercolor variant.",
            "reference_images":["data:image/png;base64,AAAA","data:image/jpeg;base64,BBBB"]
        })
    );
}

#[tokio::test]
async fn image_generation_reference_images_are_validated_against_the_input() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "image-generation-reference-error-user").unwrap();
    let thread = create_test_thread(&state, &user).await;
    let input = input_record_with_images(
        &state,
        &user,
        &thread,
        &["data:image/png;base64,AAAA", "data:image/jpeg;base64,BBBB"],
    )
    .await;
    // No upstream fixture: invalid references must be answered to the model
    // before any image request leaves the controller.
    set_thread_image_generation_model(&state, &user, &thread.id, "gpt-image-2").await;
    let thread = read_thread_for(&state, &user, thread.id).await.unwrap();
    for (call_id, reference_images, expected) in [
        (
            "call-zero",
            json!([0]),
            "reference image position 0 is out of range",
        ),
        (
            "call-beyond",
            json!([3]),
            "reference image position 3 is out of range",
        ),
        (
            "call-many",
            json!([1, 1, 1, 1, 1]),
            "at most 4 reference images are supported",
        ),
    ] {
        let tool = ResponseItem::from_value(json!({
            "type":"function_call",
            "id": format!("fc-{call_id}"),
            "call_id": call_id,
            "name": "normai_image_generation",
            "arguments": json!({"prompt":"A red circle.","reference_images":reference_images}).to_string()
        }))
        .unwrap();
        start_and_run_deferred_tool(&state, &user, &thread, input, &tool).await;
        let history = history_for(&state, &user, thread.id.clone(), 0)
            .await
            .unwrap();
        let output = history.last().unwrap();
        assert_eq!(output.payload["type"], "function_call_output");
        let value: Value =
            serde_json::from_str(output.payload["output"].as_str().unwrap()).unwrap();
        assert!(
            value["error"].as_str().unwrap().contains(expected),
            "{value}"
        );
    }

    // A turn without attached pictures answers the same way through a
    // dedicated message instead of a position error.
    let thread = create_test_thread(&state, &user).await;
    let input = input_record(&state, &user, &thread).await;
    set_thread_image_generation_model(&state, &user, &thread.id, "gpt-image-2").await;
    let thread = read_thread_for(&state, &user, thread.id).await.unwrap();
    let tool = ResponseItem::from_value(json!({
        "type":"function_call",
        "id":"fc-no-images",
        "call_id":"call-no-images",
        "name":"normai_image_generation",
        "arguments": json!({"prompt":"A red circle.","reference_images":[1]}).to_string()
    }))
    .unwrap();
    start_and_run_deferred_tool(&state, &user, &thread, input, &tool).await;
    let history = history_for(&state, &user, thread.id.clone(), 0)
        .await
        .unwrap();
    let value: Value =
        serde_json::from_str(history.last().unwrap().payload["output"].as_str().unwrap()).unwrap();
    assert!(
        value["error"]
            .as_str()
            .unwrap()
            .contains("no attached images"),
        "{value}"
    );
}

#[tokio::test]
async fn superseded_image_generation_outcomes_are_activity() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "image-generation-superseded-user").unwrap();
    let thread = create_test_thread(&state, &user).await;
    let input = input_record(&state, &user, &thread).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let body = json!({"data":[{"b64_json":"iVBORw0KGgo="}]}).to_string();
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
    insert_upstream(&state, &user, "images", &format!("http://{address}")).await;
    set_thread_image_generation_model(&state, &user, &thread.id, "gpt-image-2").await;
    let thread = read_thread_for(&state, &user, thread.id).await.unwrap();
    let thread_id = thread.id.clone();
    user_db(&state, &user, false, move |connection| {
        insert_record(
            connection,
            &thread_id,
            "input",
            json!({"role":"user","content":"newer input"}),
        );
        Ok(())
    })
    .await
    .unwrap();
    let tool = ResponseItem::from_value(json!({
        "type":"function_call",
        "id":"fc-image",
        "call_id":"call-image",
        "name":"normai_image_generation",
        "arguments": json!({"prompt":"A red circle."}).to_string()
    }))
    .unwrap();
    start_and_run_deferred_tool(&state, &user, &thread, input, &tool).await;
    server.await.unwrap();
    let history = history_for(&state, &user, thread.id.clone(), 0)
        .await
        .unwrap();
    for record in &history[history.len() - 2..] {
        assert_eq!(record.kind, "activity");
    }
    assert_eq!(
        history[history.len() - 1].payload["type"],
        "image_generation_call"
    );
}

#[tokio::test]
async fn web_search_calls_the_upstream_web_search_endpoint_and_returns_sources() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "web-search-user").unwrap();
    let thread = create_test_thread(&state, &user).await;
    let input = input_record(&state, &user, &thread).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let (headers, request) = read_http_request(&mut socket).await;
        let body = json!({
            "created": 1,
            "model": "deepseek-flash",
            "queries": ["rust release"],
            "sources": [
                {"url": "https://example.com/one", "title": "One", "snippet": "excerpt one"},
                {"url": "https://example.com/two"}
            ],
            "truncated": false,
            "usage": {"input_tokens": 9, "output_tokens": 12}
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
        (headers, request)
    });
    insert_upstream(&state, &user, "search", &format!("http://{address}")).await;
    let thread = read_thread_for(&state, &user, thread.id).await.unwrap();
    let tool = ResponseItem::from_value(json!({
        "type":"function_call",
        "id":"fc-search",
        "call_id":"call-search",
        "name":"normai_web_search",
        "arguments": json!({"query":"  rust release  "}).to_string()
    }))
    .unwrap();
    start_and_run_deferred_tool(&state, &user, &thread, input, &tool).await;
    let (headers, request) = server.await.unwrap();
    assert!(
        headers
            .lines()
            .any(|line| line.eq_ignore_ascii_case("authorization: Bearer sk-fixture"))
    );
    let expected_user_agent = format!("user-agent: cybion/{}", env!("CARGO_PKG_VERSION"));
    assert!(
        headers
            .lines()
            .any(|line| line.eq_ignore_ascii_case(&expected_user_agent))
    );
    assert!(
        headers
            .lines()
            .any(|line| line.eq_ignore_ascii_case("originator: cybion"))
    );
    assert_eq!(
        request,
        json!({"model":"deepseek-search","query":"rust release"})
    );
    let history = history_for(&state, &user, thread.id.clone(), 0)
        .await
        .unwrap();
    let output = history.last().unwrap();
    assert_eq!(output.kind, "tool_output");
    assert_eq!(output.payload["type"], "function_call_output");
    assert_eq!(output.payload["call_id"], "call-search");
    assert_eq!(
        serde_json::from_str::<Value>(output.payload["output"].as_str().unwrap()).unwrap(),
        json!({
            "status": "completed",
            "queries": ["rust release"],
            "sources": [
                {"url": "https://example.com/one", "title": "One", "snippet": "excerpt one"},
                {"url": "https://example.com/two"}
            ]
        })
    );
    // The settled call and its sources replay together as one turn.
    let items = vec![tool.value(), output.payload.clone()];
    assert_eq!(replayable_context_items(items).len(), 2);
}

#[tokio::test]
async fn web_search_failures_are_answered_to_the_model() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "web-search-failure-user").unwrap();
    let thread = create_test_thread(&state, &user).await;
    let input = input_record(&state, &user, &thread).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let mut requests = Vec::new();
        for (status, extra_header, body) in [
            (
                "400 Bad Request",
                "",
                "{\"error\":\"source must be deepseek or openai\"}",
            ),
            (
                "400 Bad Request",
                "X-Norm-Request-Id: req-too-long\r\n",
                "{\"error\":\"query_too_long\",\"message\":\"query must be at most 128 characters\"}",
            ),
            ("400 Bad Request", "", "   "),
            (
                "503 Service Unavailable",
                "",
                "{\"error\":\"provider_pool_empty\"}",
            ),
        ] {
            let (mut socket, _) = listener.accept().await.unwrap();
            requests.push(read_json_request(&mut socket).await);
            socket
                .write_all(
                    format!(
                        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\n{extra_header}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                    .as_bytes(),
                )
                .await
                .unwrap();
        }
        requests
    });
    insert_upstream(&state, &user, "search", &format!("http://{address}")).await;
    let thread = read_thread_for(&state, &user, thread.id).await.unwrap();
    for (call_id, expected) in [
        (
            "call-rejected",
            "web search was rejected (HTTP 400): source must be deepseek or openai",
        ),
        (
            "call-too-long",
            "web search was rejected (HTTP 400): query must be at most 128 characters (request req-too-long)",
        ),
        ("call-rejected-empty", "web search was rejected (HTTP 400)"),
        (
            "call-unavailable",
            "web search is temporarily unavailable (HTTP 503)",
        ),
    ] {
        let tool = ResponseItem::from_value(json!({
            "type":"function_call",
            "id": format!("fc-{call_id}"),
            "call_id": call_id,
            "name": "normai_web_search",
            "arguments": json!({"query":"rust release"}).to_string()
        }))
        .unwrap();
        start_and_run_deferred_tool(&state, &user, &thread, input, &tool).await;
        let history = history_for(&state, &user, thread.id.clone(), 0)
            .await
            .unwrap();
        let output = history.last().unwrap();
        assert_eq!(output.payload["type"], "function_call_output");
        assert_eq!(output.payload["call_id"], call_id);
        assert_eq!(
            serde_json::from_str::<Value>(output.payload["output"].as_str().unwrap()).unwrap(),
            json!({"error": expected})
        );
    }
    let requests = server.await.unwrap();
    assert_eq!(requests.len(), 4);
    assert_eq!(
        requests[0],
        json!({"model":"deepseek-search","query":"rust release"})
    );
}

#[tokio::test]
async fn web_search_empty_sources_is_completed_instead_of_failed() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "web-search-empty-user").unwrap();
    let thread = create_test_thread(&state, &user).await;
    let input = input_record(&state, &user, &thread).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let _ = read_json_request(&mut socket).await;
        let body = json!({
            "created": 1,
            "model": "deepseek-search",
            "queries": ["site:norm.ntnl.io"],
            "sources": [],
            "truncated": false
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
    });
    insert_upstream(&state, &user, "search", &format!("http://{address}")).await;
    let thread = read_thread_for(&state, &user, thread.id).await.unwrap();
    let tool = ResponseItem::from_value(json!({
        "type": "function_call",
        "id": "fc-search-empty",
        "call_id": "call-search-empty",
        "name": "normai_web_search",
        "arguments": json!({"query": "site:norm.ntnl.io"}).to_string()
    }))
    .unwrap();
    start_and_run_deferred_tool(&state, &user, &thread, input, &tool).await;
    server.await.unwrap();
    let history = history_for(&state, &user, thread.id.clone(), 0)
        .await
        .unwrap();
    let output = history.last().unwrap();
    assert_eq!(output.kind, "tool_output");
    assert_eq!(
        serde_json::from_str::<Value>(output.payload["output"].as_str().unwrap()).unwrap(),
        json!({
            "status": "completed",
            "queries": ["site:norm.ntnl.io"],
            "sources": []
        })
    );
}

#[tokio::test]
async fn web_search_arguments_are_validated_before_the_search_request() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "web-search-argument-user").unwrap();
    let thread = create_test_thread(&state, &user).await;
    let input = input_record(&state, &user, &thread).await;
    for (call_id, arguments, expected) in [
        (
            "call-missing",
            json!({}),
            "normai_web_search arguments must contain a query",
        ),
        (
            "call-empty",
            json!({"query":"   "}),
            "normai_web_search query must not be empty",
        ),
    ] {
        let tool = ResponseItem::from_value(json!({
            "type":"function_call",
            "id": format!("fc-{call_id}"),
            "call_id": call_id,
            "name": "normai_web_search",
            "arguments": arguments.to_string()
        }))
        .unwrap();
        start_and_run_deferred_tool(&state, &user, &thread, input, &tool).await;
        let history = history_for(&state, &user, thread.id.clone(), 0)
            .await
            .unwrap();
        let output = history.last().unwrap();
        assert_eq!(output.payload["type"], "function_call_output");
        let value: Value =
            serde_json::from_str(output.payload["output"].as_str().unwrap()).unwrap();
        assert!(
            value["error"].as_str().unwrap().contains(expected),
            "{value}"
        );
    }
}

#[tokio::test]
async fn superseded_web_search_outcomes_are_activity() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "web-search-superseded-user").unwrap();
    let thread = create_test_thread(&state, &user).await;
    let input = input_record(&state, &user, &thread).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let body = json!({
            "created": 1,
            "queries": ["rust release"],
            "sources": [{"url": "https://example.com/one"}]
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
    });
    insert_upstream(&state, &user, "search", &format!("http://{address}")).await;
    let thread = read_thread_for(&state, &user, thread.id).await.unwrap();
    let thread_id = thread.id.clone();
    user_db(&state, &user, false, move |connection| {
        insert_record(
            connection,
            &thread_id,
            "input",
            json!({"role":"user","content":"newer input"}),
        );
        Ok(())
    })
    .await
    .unwrap();
    let tool = ResponseItem::from_value(json!({
        "type":"function_call",
        "id":"fc-search",
        "call_id":"call-search",
        "name":"normai_web_search",
        "arguments": json!({"query":"rust release"}).to_string()
    }))
    .unwrap();
    start_and_run_deferred_tool(&state, &user, &thread, input, &tool).await;
    server.await.unwrap();
    let history = history_for(&state, &user, thread.id.clone(), 0)
        .await
        .unwrap();
    let output = history.last().unwrap();
    assert_eq!(output.kind, "activity");
    assert_eq!(output.payload["type"], "function_call_output");
}

#[test]
fn replayed_context_drops_envelopes_recorded_before_a_model_switch() {
    let items = vec![
        json!({"role":"user","content":"hello"}),
        json!({"type":"reasoning","id":"rs-1","summary":[],"encrypted_content":"cipher"}),
        json!({"type":"message","id":"msg-1","role":"assistant","content":[
            {"type":"output_text","text":"before"},
            {"type":"encrypted_content","encrypted_content":"cipher"}
        ]}),
        json!({"type":"function_call","id":"fc-1","name":"bash","call_id":"call-a","arguments":"{}","encrypted_function_args":["cipher"]}),
        json!({"type":"function_call_output","call_id":"call-a","output":[
            {"type":"input_text","text":"ok"},
            {"type":"encrypted_content","encrypted_content":"cipher"}
        ]}),
        json!({"type":"model_switch","from":{"model":"a"},"to":{"model":"b"},"endpoint_changed":false}),
        json!({"type":"reasoning","id":"rs-2","summary":[],"encrypted_content":"cipher"}),
        json!({"type":"message","id":"msg-2","role":"assistant","content":[{"type":"output_text","text":"after"}]}),
    ];
    let replay = replayable_context_items(items);
    let reasoning = replay
        .iter()
        .filter(|item| item["type"] == "reasoning")
        .collect::<Vec<_>>();
    assert_eq!(
        reasoning.iter().map(|item| &item["id"]).collect::<Vec<_>>(),
        [&json!("rs-2")],
        "only the segment recorded after the switch keeps its reasoning"
    );
    assert!(
        !replay.iter().any(|item| item["type"] == "model_switch"),
        "the barrier is a Cybion record, never an upstream item"
    );
    assert_eq!(replay[1]["content"].as_array().unwrap().len(), 1);
    assert_eq!(replay[1]["content"][0]["text"], "before");
    let call = replay
        .iter()
        .find(|item| item["call_id"] == "call-a" && item["type"] == "function_call")
        .unwrap();
    assert!(call.get("encrypted_function_args").is_none());
    let output = replay
        .iter()
        .find(|item| item["call_id"] == "call-a" && item["type"] == "function_call_output")
        .unwrap();
    assert_eq!(output["output"].as_array().unwrap().len(), 1);
    assert_eq!(output["output"][0]["text"], "ok");
}

#[test]
fn replayed_context_keeps_envelopes_when_no_switch_precedes_them() {
    let items = vec![
        json!({"role":"user","content":"hello"}),
        json!({"type":"reasoning","id":"rs-1","summary":[],"encrypted_content":"cipher"}),
        json!({"type":"message","id":"msg-1","role":"assistant","content":[
            {"type":"output_text","text":"kept"},
            {"type":"encrypted_content","encrypted_content":"cipher"}
        ]}),
    ];
    let replay = replayable_context_items(items);
    assert_eq!(replay.len(), 3);
    assert_eq!(replay[1]["encrypted_content"], "cipher");
    assert_eq!(replay[2]["content"][1]["encrypted_content"], "cipher");
}

#[test]
fn replayed_context_strips_up_to_the_newest_switch_only() {
    let items = vec![
        json!({"type":"reasoning","id":"rs-old","summary":[],"encrypted_content":"cipher"}),
        json!({"type":"model_switch","from":{"model":"a"},"to":{"model":"b"}}),
        json!({"type":"reasoning","id":"rs-mid","summary":[],"encrypted_content":"cipher"}),
        json!({"type":"model_switch","from":{"model":"b"},"to":{"model":"c"}}),
        json!({"type":"reasoning","id":"rs-new","summary":[],"encrypted_content":"cipher"}),
    ];
    let replay = replayable_context_items(items);
    assert_eq!(
        replay
            .iter()
            .map(|item| item["id"].clone())
            .collect::<Vec<_>>(),
        [json!("rs-new")]
    );
}

/// The Thread's model and upstream decide which envelopes the upstream can
/// still decode, so a switch records one barrier and the replay retires every
/// envelope recorded before it.
#[tokio::test]
async fn switching_a_thread_model_records_one_barrier_and_retires_earlier_envelopes() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "model-switch-barrier").unwrap();
    let thread = create_test_thread(&state, &user).await;
    let first_model = thread.model.clone();

    let first_input = user_db(&state, &user, true, {
        let thread_id = thread.id.clone();
        let model = first_model.clone();
        move |connection| {
            let input = insert_record(
                connection,
                &thread_id,
                "input",
                json!({"role":"user","content":"hello"}),
            );
            insert_record(
                connection,
                &thread_id,
                "response_output",
                json!({"type":"reasoning","id":"rs-1","summary":[],"content":[{"type":"reasoning_text","text":"plan one"}],"encrypted_content":"cipher"}),
            );
            insert_record(
                connection,
                &thread_id,
                "response_output",
                json!({"type":"message","id":"msg-1","role":"assistant","content":[{"type":"output_text","text":"first answer"}]}),
            );
            connection.execute(
                "INSERT INTO reasoning_audits(input_record_id,thread_id,request_kind,model,status,started_at)
                 VALUES(?,?,'inference',?, 'completed', ?)",
                params![input, &thread_id, &model, now()],
            )?;
            Ok(input)
        }
    })
    .await
    .unwrap();
    assert!(first_input > 0);

    let next_input = user_db(&state, &user, true, {
        let thread_id = thread.id.clone();
        move |connection| {
            connection.execute(
                "UPDATE threads SET model='next-model',status='running' WHERE id=?",
                [&thread_id],
            )?;
            Ok(insert_record(
                connection,
                &thread_id,
                "input",
                json!({"role":"user","content":"and now?"}),
            ))
        }
    })
    .await
    .unwrap();

    let data_dir = state.data_dir.clone();
    let manual = user_db(&state, &user, false, {
        let data_dir = data_dir.clone();
        let thread_id = thread.id.clone();
        move |connection| {
            recovery::current_context(connection, &data_dir, &thread_id, next_input, None)
        }
    })
    .await
    .unwrap();

    let (payload, barrier) = user_db(&state, &user, false, {
        let thread_id = thread.id.clone();
        move |connection| {
            Ok::<_, ApiError>(connection.query_row(
                "SELECT payload,id FROM history_records
                 WHERE thread_id=? AND kind='activity'
                   AND json_extract(payload,'$.type')='model_switch'",
                [&thread_id],
                |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)),
            )?)
        }
    })
    .await
    .unwrap();
    let payload: Value = serde_json::from_str(&payload).unwrap();
    assert_eq!(payload["from"]["model"], json!(first_model));
    assert_eq!(payload["to"]["model"], json!("next-model"));
    assert!(
        barrier >= manual.idx_head && barrier < manual.idx_tail,
        "the barrier is a protocol record, so the replayed range carries it inside the frozen tail"
    );

    let replay = replayable_context_items(manual.items.clone());
    let reasoning = replay
        .iter()
        .find(|item| item["type"] == "reasoning")
        .expect("thinking-mode providers reject a turn whose reasoning text is missing");
    assert_eq!(reasoning["content"][0]["text"], json!("plan one"));
    assert!(
        reasoning.get("encrypted_content").is_none(),
        "the previous model's envelope cannot be decoded by the next one"
    );
    assert!(!replay.iter().any(|item| item["type"] == "model_switch"));
    assert!(
        replay
            .iter()
            .any(|item| item["content"][0]["text"] == "first answer"),
        "the visible answer still replays"
    );

    // The next model's own envelope replays: it sits after the barrier.
    let tail = user_db(&state, &user, false, {
        let thread_id = thread.id.clone();
        move |connection| {
            insert_record(
                connection,
                &thread_id,
                "response_output",
                json!({"type":"reasoning","id":"rs-2","summary":[],"encrypted_content":"fresh"}),
            );
            latest_protocol_record_id(connection, &thread_id)
        }
    })
    .await
    .unwrap();
    let manual = user_db(&state, &user, false, {
        let data_dir = data_dir.clone();
        let thread_id = thread.id.clone();
        move |connection| compile_thread_context(connection, &data_dir, &thread_id, tail)
    })
    .await
    .unwrap();
    let replay = replayable_context_items(manual.items.clone());
    let reasoning = replay
        .iter()
        .filter(|item| item["type"] == "reasoning")
        .collect::<Vec<_>>();
    assert_eq!(
        reasoning
            .iter()
            .map(|item| item["id"].clone())
            .collect::<Vec<_>>(),
        [json!("rs-1"), json!("rs-2")]
    );
    assert!(reasoning[0].get("encrypted_content").is_none());
    assert_eq!(
        reasoning[1]["encrypted_content"],
        json!("fresh"),
        "the switched model's own envelope replays"
    );

    // The switched model's own request records an audit, so the barrier is not
    // repeated on later attempts.
    user_db(&state, &user, true, {
        let thread_id = thread.id.clone();
        move |connection| {
            connection.execute(
                "INSERT INTO reasoning_audits(input_record_id,thread_id,request_kind,model,status,started_at)
                 VALUES(?,?,'inference','next-model', 'completed', ?)",
                params![next_input, &thread_id, now()],
            )?;
            Ok(())
        }
    })
    .await
    .unwrap();
    user_db(&state, &user, false, {
        let data_dir = data_dir.clone();
        let thread_id = thread.id.clone();
        move |connection| {
            recovery::current_context(connection, &data_dir, &thread_id, next_input, None)
        }
    })
    .await
    .unwrap();
    let barriers: i64 = user_db(&state, &user, false, {
        let thread_id = thread.id.clone();
        move |connection| {
            Ok::<_, ApiError>(connection.query_row(
                "SELECT COUNT(*) FROM history_records
                 WHERE thread_id=? AND kind='activity'
                   AND json_extract(payload,'$.type')='model_switch'",
                [&thread_id],
                |row| row.get(0),
            )?)
        }
    })
    .await
    .unwrap();
    assert_eq!(barriers, 1, "one switch records one barrier");
}

/// Recovery replays a turn that never moved: the model is the Thread's own and
/// the account has not been repointed since the audit was written, so no
/// barrier is recorded and the Thread keeps replaying its envelopes.
#[tokio::test]
async fn a_recovered_turn_on_an_unchanged_target_records_no_barrier() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "legacy-audit-barrier").unwrap();
    let thread = create_test_thread(&state, &user).await;
    let input = user_db(&state, &user, true, {
        let thread_id = thread.id.clone();
        let model = thread.model.clone();
        move |connection| {
            connection.execute("UPDATE threads SET status='running' WHERE id=?", [&thread_id])?;
            let input = insert_record(
                connection,
                &thread_id,
                "input",
                json!({"role":"user","content":"hello"}),
            );
            connection.execute(
                "INSERT INTO reasoning_audits(input_record_id,thread_id,request_kind,model,status,started_at)
                 VALUES(?,?,'inference',?, 'completed', ?)",
                params![input, &thread_id, &model, now()],
            )?;
            Ok(input)
        }
    })
    .await
    .unwrap();
    let data_dir = state.data_dir.clone();
    user_db(&state, &user, false, {
        let data_dir = data_dir.clone();
        let thread_id = thread.id.clone();
        move |connection| recovery::current_context(connection, &data_dir, &thread_id, input, None)
    })
    .await
    .unwrap();
    let barriers: i64 = user_db(&state, &user, false, {
        let thread_id = thread.id.clone();
        move |connection| {
            Ok::<_, ApiError>(connection.query_row(
                "SELECT COUNT(*) FROM history_records
                 WHERE thread_id=? AND kind='activity'
                   AND json_extract(payload,'$.type')='model_switch'",
                [&thread_id],
                |row| row.get(0),
            )?)
        }
    })
    .await
    .unwrap();
    assert_eq!(barriers, 0);
}

#[test]
fn replayed_context_keeps_reasoning_text_a_thinking_model_must_receive() {
    let items = vec![
        json!({"role":"user","content":"go"}),
        json!({"type":"reasoning","id":"rs-1","summary":[],"content":[
            {"type":"reasoning_text","text":"plan"}
        ],"encrypted_content":"cipher"}),
        json!({"type":"function_call","id":"fc-1","name":"bash","call_id":"call-a","arguments":"{}"}),
        json!({"type":"function_call_output","call_id":"call-a","output":"ok"}),
        json!({"type":"model_switch","from":{"model":"deepseek-a"},"to":{"model":"deepseek-b"},"endpoint_changed":true}),
        json!({"role":"user","content":"next"}),
    ];
    let replay = replayable_context_items(items);
    let reasoning = replay
        .iter()
        .find(|item| item["type"] == "reasoning")
        .expect("a thinking model rejects the tool-call turn without its reasoning text");
    assert_eq!(reasoning["content"][0]["text"], json!("plan"));
    assert!(reasoning.get("encrypted_content").is_none());
    assert!(
        replay.iter().any(|item| item["call_id"] == "call-a"),
        "the tool call keeps replaying alongside the reasoning it belongs to"
    );
}

#[test]
fn a_barrier_that_did_not_move_the_replay_target_keeps_envelopes() {
    let items = vec![
        json!({"type":"reasoning","id":"rs-1","summary":[],"encrypted_content":"cipher"}),
        // A record written before schema 68 named the two addresses instead of
        // carrying `endpoint_changed`; one NULL half described no move at all.
        json!({"type":"model_switch",
            "from":{"model":"deepseek-flash","upstream_id":null},
            "to":{"model":"deepseek-flash","upstream_id":"u1"},
            "role":"system","content":"Model switched: deepseek-flash to deepseek-flash"}),
        json!({"role":"user","content":"go"}),
    ];
    let replay = replayable_context_items(items);
    assert_eq!(replay.len(), 2);
    assert_eq!(
        replay[0]["encrypted_content"],
        json!("cipher"),
        "a barrier describing no change must not strip anything"
    );
    assert!(!replay.iter().any(|item| item["type"] == "model_switch"));
}

#[tokio::test]
async fn inference_replays_the_open_notes_as_the_frozen_request_tail() {
    let (_root, state) = test_state();
    // This test is about where the notes block sits in one request. The loop
    // that would otherwise hand the turn back needs a second response from the
    // mock upstream, so it is switched off here and covered by the continuation
    // tests instead.
    set_admin_meta_int_sync(&state.admin_db_path, notes::CONTINUATION_KEY, 0).unwrap();
    let user = user_for_subject(&state, "notes-injection-user").unwrap();
    let thread = create_test_thread(&state, &user).await;
    let thread_id = thread.id.clone();
    user_db(&state, &user, true, move |connection| {
        notes::add(connection, &thread_id, &["alpha item".to_owned()], 120)?;
        // A note attached to another Thread must never reach this request.
        notes::add(connection, "another-thread", &["beta item".to_owned()], 120)?;
        Ok(())
    })
    .await
    .unwrap();
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let request = read_json_request(&mut socket).await;
        let body = json!({
            "id":"r0","end_turn":true,
            "output":[{"type":"message","id":"m0","role":"assistant","content":[{"type":"output_text","text":"done"}]}]
        }).to_string();
        socket.write_all(format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()
        ).as_bytes()).await.unwrap();
        request
    });
    let upstream = Upstream {
        name: "fixture".to_owned(),
        base_url: format!("http://{address}"),
        api_key: "fixture".to_owned(),
    };
    let input = input_record(&state, &user, &thread).await;
    let (_tx, mut rx) = tokio::sync::watch::channel(false);
    tokio::time::timeout(
        Duration::from_secs(5),
        request_agent(&state, &user, &thread, &upstream, input, &mut rx),
    )
    .await
    .unwrap()
    .unwrap();
    let request = server.await.unwrap();
    let items = request["input"].as_array().unwrap();
    assert_eq!(items.len(), 2, "{items:?}");
    assert_eq!(items[0], json!({"role":"user","content":"hello"}));
    // The tail is the last item, so everything before it stays a warm prefix.
    assert_eq!(items[1]["role"], "user");
    let block = items[1]["content"].as_str().unwrap();
    assert!(block.contains("Sticky notes (1):"), "{block}");
    assert!(block.contains("alpha item"), "{block}");
    assert!(!block.contains("beta item"), "{block}");
    // The text the model read is a frozen record, not a splice: this is what
    // makes the request a pure function of its record range.
    let stored: i64 = user_db(&state, &user, false, |connection| {
        Ok(connection.query_row(
            "SELECT COUNT(*) FROM history_records WHERE payload LIKE '%Sticky notes%'",
            [],
            |row| row.get(0),
        )?)
    })
    .await
    .unwrap();
    assert_eq!(stored, 1);
}

/// A strict Responses validator refuses replayed fields one name per request
/// (`input[9].status`, then a foreign `id`, then `content`). The turn answers
/// the first refusal inside the same inference, replaying the same context
/// without the issuer-scoped fields, so a Thread that switched to a strict model
/// keeps working instead of recording a failed turn.
#[tokio::test]
async fn inference_replays_portably_when_a_strict_validator_refuses_a_replay_field() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "portable-replay-turn-user").unwrap();
    let thread = create_test_thread(&state, &user).await;
    let thread_id = thread.id.clone();
    user_db(&state, &user, false, move |connection| {
        insert_record(
            connection,
            &thread_id,
            "response_output",
            json!({
                "type":"reasoning","id":"0b0a-uuid","status":"completed","summary":[],
                "content":[{"type":"reasoning_text","text":"private thinking"}],
                "encrypted_content":"cipher"
            }),
        );
        insert_record(
            connection,
            &thread_id,
            "response_output",
            json!({
                "type":"function_call","id":"fc-uuid","status":"completed",
                "name":"list_manuals","call_id":"call-a","arguments":"{}"
            }),
        );
        insert_record(
            connection,
            &thread_id,
            "tool_output",
            json!({"type":"function_call_output","call_id":"call-a","output":"{}"}),
        );
        Ok(())
    })
    .await
    .unwrap();
    let input = input_record(&state, &user, &thread).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.unwrap();
        let refused = read_json_request(&mut socket).await;
        let body = json!({
            "error":{
                "message":"Unknown parameter: 'input[1].status'.",
                "type":"invalid_request_error",
                "param":"input[1].status",
                "code":"unknown_parameter"
            }
        })
        .to_string();
        socket
            .write_all(
                format!(
                    "HTTP/1.1 400 Bad Request\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                )
                .as_bytes(),
            )
            .await
            .unwrap();
        let (mut socket, _) = listener.accept().await.unwrap();
        let replayed = read_json_request(&mut socket).await;
        let body = json!({
            "id":"r1","end_turn":true,
            "output":[{"type":"message","id":"m1","role":"assistant","content":[{"type":"output_text","text":"done"}]}]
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
        (refused, replayed)
    });
    let upstream = Upstream {
        name: "fixture".to_owned(),
        base_url: format!("http://{address}"),
        api_key: "fixture".to_owned(),
    };
    let (_tx, mut rx) = watch::channel(false);
    tokio::time::timeout(
        Duration::from_secs(5),
        request_agent(&state, &user, &thread, &upstream, input, &mut rx),
    )
    .await
    .unwrap()
    .unwrap();
    let (refused, replayed) = server.await.unwrap();
    let refused_items = refused["input"].as_array().unwrap();
    assert!(
        refused_items
            .iter()
            .any(|item| item.get("status").is_some()),
        "the first attempt replays the recorded item verbatim: {refused_items:?}"
    );
    let items = replayed["input"].as_array().unwrap();
    assert!(
        items
            .iter()
            .all(|item| item.get("id").is_none() && item.get("status").is_none()),
        "the replay drops the ids and statuses of the model that issued them: {items:?}"
    );
    assert!(
        !items.iter().any(|item| item["type"] == "reasoning"),
        "a reasoning item with nothing but foreign thinking text disappears: {items:?}"
    );
    assert!(
        items.iter().any(|item| item["call_id"] == "call-a"),
        "the tool call it belongs to keeps replaying: {items:?}"
    );
    let failed: i64 = user_db(&state, &user, false, |connection| {
        Ok(connection.query_row(
            "SELECT COUNT(*) FROM history_records WHERE payload LIKE '%Request failed%'",
            [],
            |row| row.get(0),
        )?)
    })
    .await
    .unwrap();
    assert_eq!(failed, 0, "the repaired turn never fails the Thread");
}

#[tokio::test]
async fn a_turn_that_still_owes_a_note_is_sent_back_with_the_runtime_nudge() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "continuation-loop-user").unwrap();
    let thread = create_test_thread(&state, &user).await;
    let note_id = user_db(&state, &user, true, {
        let thread_id = thread.id.clone();
        move |connection| notes::add(connection, &thread_id, &["pay the rent".to_owned()], 120)
    })
    .await
    .unwrap()
    .0[0]
        .id
        .clone();

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let mut requests = Vec::new();
        // The mock stops when the controller stops asking, so a loop that never
        // hands the turn back fails the assertion instead of hanging the suite.
        while let Ok(Ok((mut socket, _))) =
            tokio::time::timeout(Duration::from_secs(3), listener.accept()).await
        {
            let request = read_json_request(&mut socket).await;
            requests.push(request);
            // The first answer claims to be finished; the kernel should refuse to
            // end the turn and ask again. The second closes the note through the
            // tool, so the third is the model's real summary.
            let body = match requests.len() {
                1 => json!({"id":"r0","end_turn":true,"output":[{"type":"message","id":"m0","role":"assistant","content":[{"type":"output_text","text":"I will start."}]}]}),
                2 => json!({"id":"r1","end_turn":false,"output":[{"type":"function_call","id":"fc1","call_id":"call_1","name":"cross_out_notes","arguments":format!("{{\"note_ids\":[\"{note_id}\"]}}")}]}),
                _ => json!({"id":"r2","end_turn":true,"output":[{"type":"message","id":"m2","role":"assistant","content":[{"type":"output_text","text":"done"}]}]}),
            }
            .to_string();
            let _ = socket
                .write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                    .as_bytes(),
                )
                .await;
        }
        requests
    });
    let upstream = Upstream {
        name: "fixture".to_owned(),
        base_url: format!("http://{address}"),
        api_key: "fixture".to_owned(),
    };
    // A live turn runs with the Thread marked running; the loop treats any other
    // state as superseded.
    user_db(&state, &user, true, {
        let thread_id = thread.id.clone();
        move |connection| {
            connection.execute(
                "UPDATE threads SET status='running' WHERE id=?",
                [thread_id],
            )?;
            Ok(())
        }
    })
    .await
    .unwrap();
    let input = input_record(&state, &user, &thread).await;
    let (_tx, mut rx) = tokio::sync::watch::channel(false);
    let (_, text) = tokio::time::timeout(
        Duration::from_secs(20),
        request_agent(&state, &user, &thread, &upstream, input, &mut rx),
    )
    .await
    .unwrap()
    .unwrap();
    let requests = server.await.unwrap();
    assert_eq!(requests.len(), 3, "the turn was never handed back");
    assert_eq!(text, "done");
    let items = requests[1]["input"].as_array().unwrap();
    let last = items.last().unwrap();
    assert_eq!(last["role"], "user");
    let nudge = last["content"].as_str().unwrap();
    assert!(
        nudge.contains(&format!(
            "[Runtime continuation 1 of {}",
            continuation::MAX_PER_TURN
        )),
        "{nudge}"
    );
    // The nudge closes the tail: the freeze puts it after the notes and the
    // spend line, and nothing follows it.
    assert!(nudge.trim_end().len() > 40, "{nudge}");
    // The nudge is the last thing the model reads; the turn's own words and the
    // assistant message it just wrote stay above it.
    assert!(items.iter().any(|item| item["role"] == "user"));
    let stored: i64 = user_db(&state, &user, false, |connection| {
        Ok(connection.query_row(
            "SELECT COUNT(*) FROM history_records WHERE kind='activity' AND json_extract(payload,'$.type')='notes_continuation'",
            [],
            |row| row.get(0),
        )?)
    })
    .await
    .unwrap();
    assert_eq!(stored, 1);
}

/// The shape that used to end a turn with "provider reused a tool call ID with different
/// content": the final snapshot repeats a call under another item id. The history keeps
/// the one record, so the call is not lost and the turn survives.
#[tokio::test]
async fn a_repeated_call_in_the_final_snapshot_is_one_history_record() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "reused-call-user").unwrap();
    let thread = create_test_thread(&state, &user).await;
    let input = input_record(&state, &user, &thread).await;
    let done = ResponseItem::from_value(json!({
        "type": "function_call",
        "id": "item_done",
        "call_id": "call_00_x",
        "name": "list_manuals",
        "arguments": "{}"
    }))
    .unwrap();
    let copy = ResponseItem::from_value(json!({
        "type": "function_call",
        "id": "item_snapshot",
        "call_id": "call_00_x",
        "name": "list_manuals",
        "arguments": "{}"
    }))
    .unwrap();
    let ids = append_response_output_items(&state, &user, &thread, input, &[done])
        .await
        .unwrap();
    let again = append_response_output_items(&state, &user, &thread, input, &[copy])
        .await
        .unwrap();
    assert_eq!(
        ids, again,
        "the copy names the record of the call it repeats"
    );
    let records = history_for(&state, &user, thread.id.clone(), 0)
        .await
        .unwrap();
    assert_eq!(
        records
            .iter()
            .filter(|record| record.kind == "response_output")
            .count(),
        1
    );
}

/// The endpoint belongs to the account, so a turn that keeps the model and
/// leaves the account where it was writes no barrier. Reading the Thread's own
/// `upstream_id` (NULL on every Thread since schema 67) made each turn look like
/// a move to another endpoint, and every request recorded a `model_switch` that
/// said nothing.
#[test]
fn a_turn_on_the_account_endpoint_is_not_a_model_switch() {
    fn insert_audit(connection: &Connection, model: &str, started_at: i64) {
        connection
            .execute(
                "INSERT INTO reasoning_audits(thread_id,request_kind,model,status,started_at)
                 VALUES('switch-thread','inference',?,'completed',?)",
                params![model, started_at],
            )
            .unwrap();
    }
    fn barriers(connection: &Connection) -> i64 {
        connection
            .query_row(
                "SELECT count(*) FROM history_records WHERE thread_id='switch-thread'
                   AND kind='activity'
                   AND json_extract(payload,'$.type')='model_switch'",
                [],
                |row| row.get(0),
            )
            .unwrap()
    }
    fn forget_barriers(connection: &Connection) {
        connection
            .execute(
                "DELETE FROM history_records WHERE thread_id='switch-thread'",
                [],
            )
            .unwrap();
    }

    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("switch.sqlite3");
    let mut connection = open_user(&path, true).unwrap();
    upstreams::store(&connection, "http://127.0.0.1:1/v1", "sk-fixture").unwrap();
    connection
        .execute(
            "INSERT INTO threads(id,title,model,status,created_at,updated_at)
             VALUES('switch-thread','x','fixture-model','idle',1,1)",
            [],
        )
        .unwrap();

    insert_audit(&connection, "fixture-model", now());
    ensure_model_switch_barrier(&mut connection, "switch-thread").unwrap();
    assert_eq!(barriers(&connection), 0, "same model, unchanged endpoint");

    // The account was repointed at another host after the audit was written, so
    // this turn replays to a host whose envelopes it cannot decode.
    forget_barriers(&connection);
    insert_audit(&connection, "fixture-model", 1);
    upstreams::store(&connection, "http://127.0.0.1:2/v1", "sk-fixture").unwrap();
    ensure_model_switch_barrier(&mut connection, "switch-thread").unwrap();
    assert_eq!(
        barriers(&connection),
        1,
        "the account moved to another host"
    );

    forget_barriers(&connection);
    insert_audit(&connection, "other-model", now());
    ensure_model_switch_barrier(&mut connection, "switch-thread").unwrap();
    assert_eq!(barriers(&connection), 1, "another model is a switch");
}

#[tokio::test]
async fn stream_failure_after_partial_reasoning_feeds_retry_notice_into_next_request_tail() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "stream-retry-tail-user").unwrap();
    let thread = create_test_thread(&state, &user).await;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let mut requests = Vec::new();
        // Attempt 1: stream partial reasoning, then drop before response.completed.
        {
            let (mut socket, _) = listener.accept().await.unwrap();
            requests.push(read_json_request(&mut socket).await);
            let sse = concat!(
                "event: response.created\n",
                "data: {\"type\":\"response.created\",\"response\":{\"id\":\"resp_1\"}}\n\n",
                "event: response.output_item.added\n",
                "data: {\"type\":\"response.output_item.added\",\"output_index\":0,\"item\":{\"id\":\"rs_1\",\"type\":\"reasoning\",\"status\":\"in_progress\",\"summary\":[]}}\n\n",
                "event: response.reasoning_summary_text.delta\n",
                "data: {\"type\":\"response.reasoning_summary_text.delta\",\"item_id\":\"rs_1\",\"output_index\":0,\"summary_index\":0,\"delta\":\"Planning a large rewrite\"}\n\n"
            );
            socket
                .write_all(
                    format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{sse}",
                        sse.len()
                    )
                    .as_bytes(),
                )
                .await
                .unwrap();
        }
        // Attempt 2: automatic retry succeeds and captures the updated tail.
        {
            let (mut socket, _) = listener.accept().await.unwrap();
            requests.push(read_json_request(&mut socket).await);
            let body = json!({
                "id": "resp_2",
                "end_turn": true,
                "output": [{
                    "type": "message",
                    "id": "m_2",
                    "role": "assistant",
                    "content": [{"type": "output_text", "text": "split into smaller chunks"}]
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
        requests
    });
    let upstream = Upstream {
        name: "fixture".to_owned(),
        base_url: format!("http://{address}"),
        api_key: "fixture".to_owned(),
    };
    let input = input_record(&state, &user, &thread).await;
    let (_tx, mut rx) = tokio::sync::watch::channel(false);
    tokio::time::timeout(
        Duration::from_secs(10),
        request_agent(&state, &user, &thread, &upstream, input, &mut rx),
    )
    .await
    .unwrap()
    .unwrap();
    let requests = server.await.unwrap();
    assert_eq!(requests.len(), 2);

    let first_items = requests[0]["input"].as_array().unwrap();
    let second_items = requests[1]["input"].as_array().unwrap();
    assert_eq!(first_items.len(), 2, "{first_items:?}");
    assert_eq!(second_items.len(), 2, "{second_items:?}");
    // Everything before the tail stays byte-for-byte identical so prompt caches survive.
    assert_eq!(first_items[0], second_items[0]);

    let first_tail = first_items[1]["content"].as_str().unwrap();
    assert!(
        !first_tail.contains("[Runtime retry notice"),
        "{first_tail}"
    );

    assert_eq!(second_items[1]["role"], "user");
    let second_tail = second_items[1]["content"].as_str().unwrap();
    assert!(
        second_tail.contains("[Runtime retry notice"),
        "{second_tail}"
    );
    assert!(
        second_tail.contains("stream closed before response.completed"),
        "{second_tail}"
    );
    assert!(
        second_tail.contains("partial reasoning had already arrived"),
        "{second_tail}"
    );
    assert!(
        second_tail.contains("split it into smaller incremental steps"),
        "{second_tail}"
    );
}
