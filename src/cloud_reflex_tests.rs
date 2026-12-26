use super::*;

fn reflex_connection() -> Connection {
    let mut connection = Connection::open_in_memory().unwrap();
    ensure_user_schema(&mut connection).unwrap();
    connection
        .execute(
            "INSERT INTO threads(id,title,model,status,created_at,updated_at)
             VALUES('th','Reflex Thread','model','running',?1,?1)",
            [now()],
        )
        .unwrap();
    connection
}

fn push_record(connection: &Connection, thread_id: &str, kind: &str, payload: Value) -> i64 {
    persist_history_record(
        connection,
        HistoryRecordInsert {
            thread_id,
            kind,
            payload: &payload,
            created_at: now(),
        },
    )
    .unwrap()
}

fn push_bash_call_and_result(
    connection: &Connection,
    thread_id: &str,
    call_id: &str,
    command: &str,
    exit_code: i32,
    stdout: &str,
    stderr: &str,
) -> (i64, i64) {
    let call_rec = push_record(
        connection,
        thread_id,
        "response_output",
        json!({
            "type": "function_call",
            "call_id": call_id,
            "name": "bash",
            "arguments": json!({ "command": command }).to_string(),
        }),
    );
    let out_rec = push_record(
        connection,
        thread_id,
        "tool_output",
        json!({
            "type": "function_call_output",
            "call_id": call_id,
            "output": json!({
                "exit_code": exit_code,
                "stdout": stdout,
                "stderr": stderr,
            })
            .to_string(),
        }),
    );
    (call_rec, out_rec)
}

#[test]
fn builtin_reflex_pack_compiles_cleanly() {
    let pack = reflex_runtime::builtin_pack();
    let compiled = pack.compile().unwrap();
    assert_eq!(compiled.pack_id, "cybion-builtin-reflexes-v1");
    assert!(compiled.rules.len() >= 5);
}

#[test]
fn delivered_reflex_hint_lands_in_append_only_tail_and_persists_feedback() {
    let mut connection = reflex_connection();
    let dir = tempfile::tempdir().unwrap();
    let input_id = push_record(
        &connection,
        "th",
        "input",
        json!({ "role": "user", "content": "fetch github repo metadata" }),
    );
    push_bash_call_and_result(
        &connection,
        "th",
        "call-gh-403",
        "curl -s https://api.github.com/repos/zccz14/reflex",
        22,
        "",
        "curl: (22) api.github.com returned 403 API rate limit exceeded",
    );

    let hub =
        reflex_runtime::ReflexHub::with_config(reflex_runtime::builtin_pack(), 0.0, true).unwrap();
    let compiled = recovery::current_context_with_reflex(
        &mut connection,
        dir.path(),
        "user-1",
        "th",
        input_id,
        None,
        Some(&hub),
    )
    .unwrap();

    let last = compiled.items.last().unwrap();
    assert_eq!(last["role"], "user");
    let tail_text = last["content"].as_str().unwrap();
    assert!(
        tail_text.contains("[reflex · github-403-use-gh]"),
        "expected reflex hint in tail: {tail_text}"
    );
    assert!(tail_text.contains("gh api"), "{tail_text}");

    let feedback_status: String = connection
        .query_row(
            "SELECT json_extract(payload, '$.status') FROM history_records
             WHERE thread_id='th' AND kind='activity'
               AND json_extract(payload, '$.type')='reflex_feedback'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(feedback_status, "delivered");
}

#[test]
fn shadow_holdout_suppresses_hint_from_tail_and_records_symmetric_feedback() {
    let mut connection = reflex_connection();
    let dir = tempfile::tempdir().unwrap();
    let input_id = push_record(
        &connection,
        "th",
        "input",
        json!({ "role": "user", "content": "fetch github repo metadata" }),
    );
    push_bash_call_and_result(
        &connection,
        "th",
        "call-gh-403",
        "curl -s https://api.github.com/repos/zccz14/reflex",
        22,
        "",
        "api.github.com 403 rate limit exceeded",
    );

    let hub =
        reflex_runtime::ReflexHub::with_config(reflex_runtime::builtin_pack(), 1.0, true).unwrap();
    let compiled = recovery::current_context_with_reflex(
        &mut connection,
        dir.path(),
        "user-shadow",
        "th",
        input_id,
        None,
        Some(&hub),
    )
    .unwrap();

    let last = compiled.items.last().unwrap();
    let tail_text = last["content"].as_str().unwrap();
    assert!(
        !tail_text.contains("[reflex"),
        "shadow-withheld hint must never leak into model prompt: {tail_text}"
    );

    let feedback_status: String = connection
        .query_row(
            "SELECT json_extract(payload, '$.status') FROM history_records
             WHERE thread_id='th' AND kind='activity'
               AND json_extract(payload, '$.type')='reflex_feedback'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(feedback_status, "shadow_withheld");
}

#[test]
fn reflex_survives_compaction_checkpoint_and_catches_compaction_amnesia() {
    let mut connection = reflex_connection();
    let dir = tempfile::tempdir().unwrap();
    let input_id = push_record(
        &connection,
        "th",
        "input",
        json!({ "role": "user", "content": "build project" }),
    );
    push_bash_call_and_result(
        &connection,
        "th",
        "call-1",
        "cargo test",
        101,
        "",
        "error[E0433]: failed to resolve: use of undeclared crate `missing_mod`",
    );
    // Simulate a compaction checkpoint wiping the pre-checkpoint LLM context.
    push_record(
        &connection,
        "th",
        "checkpoint",
        json!({ "role": "developer", "content": "Summary of earlier work" }),
    );
    push_bash_call_and_result(
        &connection,
        "th",
        "call-2",
        "cargo test",
        101,
        "",
        "error[E0433]: failed to resolve: use of undeclared crate `missing_mod`",
    );

    let hub =
        reflex_runtime::ReflexHub::with_config(reflex_runtime::builtin_pack(), 0.0, true).unwrap();
    let compiled = recovery::current_context_with_reflex(
        &mut connection,
        dir.path(),
        "user-compact",
        "th",
        input_id,
        None,
        Some(&hub),
    )
    .unwrap();

    let last = compiled.items.last().unwrap();
    let tail_text = last["content"].as_str().unwrap();
    assert!(
        tail_text.contains("[reflex · same-error-repeat-stop-retrying]"),
        "expected compaction-proof repeated error reflex: {tail_text}"
    );
}

#[test]
fn disabled_reflex_hub_emits_nothing_and_audit_summarizes_rct_tapes() {
    let mut connection = reflex_connection();
    let dir = tempfile::tempdir().unwrap();
    let input_id = push_record(
        &connection,
        "th",
        "input",
        json!({ "role": "user", "content": "test disabled" }),
    );
    push_bash_call_and_result(
        &connection,
        "th",
        "call-1",
        "curl -s https://api.github.com/user",
        22,
        "",
        "api.github.com 403 rate limit exceeded",
    );

    let off =
        reflex_runtime::ReflexHub::with_config(reflex_runtime::builtin_pack(), 0.0, false).unwrap();
    let compiled = recovery::current_context_with_reflex(
        &mut connection,
        dir.path(),
        "user-off",
        "th",
        input_id,
        None,
        Some(&off),
    )
    .unwrap();
    assert!(
        !compiled.items.last().unwrap()["content"]
            .as_str()
            .unwrap()
            .contains("[reflex")
    );

    // Now deliver on th (treatment) and shadow-withhold on th-shadow, then audit both.
    let treat_hub =
        reflex_runtime::ReflexHub::with_config(reflex_runtime::builtin_pack(), 0.0, true).unwrap();
    recovery::current_context_with_reflex(
        &mut connection,
        dir.path(),
        "user-audit",
        "th",
        input_id,
        None,
        Some(&treat_hub),
    )
    .unwrap();
    push_bash_call_and_result(&connection, "th", "call-fix", "gh api /user", 0, "{}", "");

    connection
        .execute(
            "INSERT INTO threads(id,title,model,status,created_at,updated_at)
             VALUES('th-shadow','Shadow Thread','model','running',?1,?1)",
            [now()],
        )
        .unwrap();
    let shadow_input = push_record(
        &connection,
        "th-shadow",
        "input",
        json!({ "role": "user", "content": "shadow test" }),
    );
    push_bash_call_and_result(
        &connection,
        "th-shadow",
        "call-s1",
        "curl -s https://api.github.com/user",
        22,
        "",
        "api.github.com 403 rate limit exceeded",
    );
    let shadow_hub =
        reflex_runtime::ReflexHub::with_config(reflex_runtime::builtin_pack(), 1.0, true).unwrap();
    recovery::current_context_with_reflex(
        &mut connection,
        dir.path(),
        "user-audit",
        "th-shadow",
        shadow_input,
        None,
        Some(&shadow_hub),
    )
    .unwrap();
    push_bash_call_and_result(
        &connection,
        "th-shadow",
        "call-s2",
        "curl -s https://api.github.com/user",
        22,
        "",
        "api.github.com 403 rate limit exceeded",
    );

    let report = treat_hub.audit_user_db(&connection, "30d").unwrap();
    assert_eq!(report.audit.tapes_analyzed, 2);
    assert_eq!(report.audit.total_delivered, 1);
    assert_eq!(report.audit.total_shadow_withheld, 1);
    assert_eq!(report.audit.receipts.break_out, 1);
    assert_eq!(report.audit.treatment_repeat_rate, Some(0.0));
    assert_eq!(report.audit.shadow_repeat_rate, Some(1.0));
    assert_eq!(report.audit.repeat_rate_reduction, Some(1.0));
    assert_eq!(report.recent_events.len(), 2);
}

#[test]
fn warm_session_parallel_notify_record_produces_hint_on_next_turn_poll() {
    let mut connection = reflex_connection();
    let dir = tempfile::tempdir().unwrap();
    let input_id = push_record(
        &connection,
        "th",
        "input",
        json!({ "role": "user", "content": "run cargo check" }),
    );
    let hub =
        reflex_runtime::ReflexHub::with_config(reflex_runtime::builtin_pack(), 0.0, true).unwrap();
    // First compile warms the thread's AsyncReflexWorker slot.
    let first = recovery::current_context_with_reflex(
        &mut connection,
        dir.path(),
        "user-warm",
        "th",
        input_id,
        None,
        Some(&hub),
    )
    .unwrap();
    assert!(
        !first.items.last().unwrap()["content"]
            .as_str()
            .unwrap()
            .contains("[reflex")
    );

    // Subsequent tool call + failure are pushed non-blockingly via notify_record.
    let call_payload = json!({
        "type": "function_call",
        "call_id": "call-lock",
        "name": "bash",
        "arguments": json!({ "command": "cargo test --locked" }).to_string(),
    });
    let call_id = push_record(&connection, "th", "response_output", call_payload.clone());
    hub.notify_record(
        "user-warm",
        "th",
        call_id,
        "response_output",
        &call_payload,
        now(),
    );

    let out_payload = json!({
        "type": "function_call_output",
        "call_id": "call-lock",
        "output": json!({
            "exit_code": 101,
            "stdout": "",
            "stderr": "error: the lock file Cargo.lock needs to be updated but --locked was passed to prevent this",
        })
        .to_string(),
    });
    let out_id = push_record(&connection, "th", "tool_output", out_payload.clone());
    hub.notify_record(
        "user-warm",
        "th",
        out_id,
        "tool_output",
        &out_payload,
        now(),
    );

    // Give the background OS thread a brief moment to step the queued event.
    std::thread::sleep(std::time::Duration::from_millis(20));

    let second = recovery::current_context_with_reflex(
        &mut connection,
        dir.path(),
        "user-warm",
        "th",
        input_id,
        None,
        Some(&hub),
    )
    .unwrap();
    let tail_text = second.items.last().unwrap()["content"].as_str().unwrap();
    assert!(
        tail_text.contains("[reflex · cargo-locked-out-of-sync]"),
        "expected warm worker reflex hint: {tail_text}"
    );

    let persisted_feedback_id: i64 = connection
        .query_row(
            "SELECT id FROM history_records WHERE thread_id='th' AND kind='activity' AND payload LIKE '%reflex_feedback%' ORDER BY id DESC LIMIT 1",
            [],
            |row| row.get(0),
        )
        .unwrap();
    let report = hub.audit_user_db(&connection, "30d").unwrap();
    assert_eq!(report.recent_events.len(), 1);
    assert_eq!(report.recent_events[0].record_id, persisted_feedback_id);
    assert_eq!(report.recent_events[0].thread_id, "th");
    assert_eq!(
        report.recent_events[0].reflex_id,
        "cargo-locked-out-of-sync"
    );
}
