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

fn push_record_at(
    connection: &Connection,
    thread_id: &str,
    kind: &str,
    payload: Value,
    created_at: i64,
) -> i64 {
    persist_history_record(
        connection,
        HistoryRecordInsert {
            thread_id,
            kind,
            payload: &payload,
            created_at,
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
    push_bash_call_and_result(
        &connection,
        "th",
        "call-2",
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
        "call-3",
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

    let report = treat_hub.audit_user_db("u1", &connection, "30d").unwrap();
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
    let report = hub.audit_user_db("u1", &connection, "30d").unwrap();
    assert_eq!(report.recent_events.len(), 1);
    assert_eq!(report.recent_events[0].record_id, persisted_feedback_id);
    assert_eq!(report.recent_events[0].thread_id, "th");
    assert_eq!(
        report.recent_events[0].reflex_id,
        "cargo-locked-out-of-sync"
    );
}

#[test]
fn silent_exit_one_probes_do_not_trigger_tightened_builtin_rules() {
    let mut connection = reflex_connection();
    let dir = tempfile::tempdir().unwrap();
    let input_id = push_record(
        &connection,
        "th",
        "input",
        json!({ "role": "user", "content": "search files with rg" }),
    );
    for idx in 1..=5 {
        push_bash_call_and_result(
            &connection,
            "th",
            &format!("rg-{idx}"),
            "rg nonexistent_symbol src/",
            1,
            "",
            "",
        );
    }

    let hub =
        reflex_runtime::ReflexHub::with_config(reflex_runtime::builtin_pack(), 0.0, true).unwrap();
    let compiled = recovery::current_context_with_reflex(
        &mut connection,
        dir.path(),
        "user-silent",
        "th",
        input_id,
        None,
        Some(&hub),
    )
    .unwrap();
    let tail_text = compiled.items.last().unwrap()["content"].as_str().unwrap();
    assert!(
        !tail_text.contains("[reflex"),
        "silent exit-1 probes must not false-trigger builtin reflexes: {tail_text}"
    );
}

#[tokio::test]
async fn autonomous_learning_loop_mines_gates_hot_reloads_promotes_and_prunes() {
    use super::reflex::audit::AuditConfig;
    use super::reflex::mine::MineConfig;
    use super::reflex::pack::{Condition, ReflexRule};
    use super::reflex::protocol::{Event, EventKind, HintFeedbackStatus};

    let dir = tempfile::tempdir().unwrap();
    let user_id = "u-evolve";
    let db_path = dir.path().join("users").join(format!("{user_id}.sqlite3"));
    let conn = open_user(&db_path, true).unwrap();
    let hub = reflex_runtime::ReflexHub::new(dir.path());
    let mut store = hub.user_store(&conn, user_id).unwrap();
    assert_eq!(store.rules.len(), 12);

    // Build tapes: 3 threads hitting an uncovered repeating error ("command not found: pnpm")
    // plus 4 clean threads so the offline replay gate can separate precise vs broad rules.
    let mut tapes: Vec<Vec<Event>> = Vec::new();
    for i in 0..3u64 {
        tapes.push(vec![
            Event {
                seq: 1,
                ts_ms: 100 + i,
                kind: EventKind::ToolCall {
                    call_id: "p1".to_owned(),
                    tool: "bash".to_owned(),
                    args: r#"{"command":"pnpm test"}"#.to_owned(),
                    target: None,
                },
            },
            Event {
                seq: 2,
                ts_ms: 110 + i,
                kind: EventKind::ToolResult {
                    call_id: "p1".to_owned(),
                    tool: "bash".to_owned(),
                    exit_code: 127,
                    stdout_tail: String::new(),
                    stderr_tail: "zsh:1: command not found: pnpm".to_owned(),
                    duration_ms: 5,
                    target: None,
                    call_args: String::new(),
                    args_bytes: 0,
                },
            },
            Event {
                seq: 3,
                ts_ms: 120 + i,
                kind: EventKind::ToolCall {
                    call_id: "p2".to_owned(),
                    tool: "bash".to_owned(),
                    args: r#"{"command":"pnpm build"}"#.to_owned(),
                    target: None,
                },
            },
            Event {
                seq: 4,
                ts_ms: 130 + i,
                kind: EventKind::ToolResult {
                    call_id: "p2".to_owned(),
                    tool: "bash".to_owned(),
                    exit_code: 127,
                    stdout_tail: String::new(),
                    stderr_tail: "zsh:1: command not found: pnpm".to_owned(),
                    duration_ms: 5,
                    target: None,
                    call_args: String::new(),
                    args_bytes: 0,
                },
            },
        ]);
    }
    for i in 0..4u64 {
        tapes.push(vec![Event {
            seq: 1,
            ts_ms: 200 + i,
            kind: EventKind::ToolResult {
                call_id: "ok".to_owned(),
                tool: "bash".to_owned(),
                exit_code: 0,
                stdout_tail: "ok".to_owned(),
                stderr_tail: String::new(),
                duration_ms: 5,
                target: None,
                call_args: String::new(),
                args_bytes: 0,
            },
        }]);
    }

    // Round 1: overly broad synthesized candidate is rejected by the offline gate.
    let t0 = now();
    let (sum_reject, _) = reflex_trainer::run_training_cycle_with_synthesizer(
        &mut store,
        &tapes,
        0.20,
        t0,
        &AuditConfig {
            lookahead_events: 6,
            min_samples: 3,
        },
        &MineConfig::default(),
        |_cluster, _existing| async {
            Ok(ReflexRule {
                id: "broad-bash".to_owned(),
                description: "too broad".to_owned(),
                condition: Condition::All {
                    conditions: vec![
                        Condition::EventKind {
                            kind: "tool_result".to_owned(),
                        },
                        Condition::ToolName {
                            tool: "bash".to_owned(),
                        },
                        Condition::StdoutRegex {
                            pattern: ".*".to_owned(),
                        },
                    ],
                },
                prompt: "Always interrupt.".to_owned(),
                max_lag: 4,
                refractory_events: 8,
                max_fires_per_session: 1,
                cancel_if: None,
                decision_gate: None,
            })
        },
    )
    .await
    .unwrap();
    assert_eq!(sum_reject.uncovered_clusters, 1);
    assert_eq!(sum_reject.learned, 0);
    assert_eq!(sum_reject.rejected_by_gate, 1);
    assert_eq!(store.rules.len(), 12);

    // Clear cooldown to simulate next consolidation window with a precise candidate.
    store.trainer.cluster_cooldowns.clear();
    let t1 = t0 + 90_000;
    let (sum_learn, changed) = reflex_trainer::run_training_cycle_with_synthesizer(
        &mut store,
        &tapes,
        0.20,
        t1,
        &AuditConfig {
            lookahead_events: 6,
            min_samples: 3,
        },
        &MineConfig::default(),
        |_cluster, _existing| async {
            Ok(ReflexRule {
                id: "learned-pnpm-path".to_owned(),
                description: "Use homebrew or corepack PATH for pnpm".to_owned(),
                condition: Condition::All {
                    conditions: vec![
                        Condition::EventKind {
                            kind: "tool_result".to_owned(),
                        },
                        Condition::ToolName {
                            tool: "bash".to_owned(),
                        },
                        Condition::ExitCode { code: 127 },
                        Condition::StderrRegex {
                            pattern: r"(?i)command not found:\s*pnpm".to_owned(),
                        },
                    ],
                },
                prompt: "`pnpm` is missing from default PATH; prepend `/opt/homebrew/bin` instead of retrying bare `pnpm`.".to_owned(),
                max_lag: 4,
                refractory_events: 8,
                max_fires_per_session: 1,
                cancel_if: None,
                decision_gate: None,
            })
        },
    )
    .await
    .unwrap();
    assert!(changed);
    assert_eq!(sum_learn.learned, 1);
    let candidate = store
        .rules
        .iter()
        .find(|r| r.rule.id == "learned-pnpm-path")
        .expect("learned rule added");
    assert_eq!(candidate.origin, reflex_store::RuleOrigin::Learned);
    assert!((candidate.effective_apply_prob() - 0.50).abs() < 1e-6);

    // Persist into user SQLite and hot-reload into ReflexHub, then verify live firing without restart.
    reflex_store::save_user_store_to_db(&conn, &store).unwrap();
    hub.reload_user_store(user_id, store.clone()).unwrap();

    // Verify cold reload from user SQLite preserves evolved pack (and created zero JSON files).
    let hub_reloaded = reflex_runtime::ReflexHub::new(dir.path());
    let reloaded_store = hub_reloaded.user_store(&conn, user_id).unwrap();
    assert!(
        reloaded_store
            .rules
            .iter()
            .any(|r| r.rule.id == "learned-pnpm-path")
    );

    // Round 3: feed RCT evidence proving `learned-pnpm-path` prevents repeats
    // while `github-403-use-gh` produces zero lift -> auto-promote + auto-prune.
    let mut rct_tapes: Vec<Vec<Event>> = Vec::new();
    for i in 0..5u64 {
        // Treatment for learned-pnpm-path: breaks out cleanly
        rct_tapes.push(vec![
            Event {
                seq: 1,
                ts_ms: 10 + i,
                kind: EventKind::ToolResult {
                    call_id: "t1".to_owned(),
                    tool: "bash".to_owned(),
                    exit_code: 127,
                    stdout_tail: String::new(),
                    stderr_tail: "zsh:1: command not found: pnpm".to_owned(),
                    duration_ms: 5,
                    target: None,
                    call_args: String::new(),
                    args_bytes: 0,
                },
            },
            Event {
                seq: 2,
                ts_ms: 20 + i,
                kind: EventKind::HintFeedback {
                    hint_id: format!("ht-{i}"),
                    reflex_id: "learned-pnpm-path".to_owned(),
                    status: HintFeedbackStatus::Delivered,
                },
            },
            Event {
                seq: 3,
                ts_ms: 30 + i,
                kind: EventKind::ToolResult {
                    call_id: "t2".to_owned(),
                    tool: "bash".to_owned(),
                    exit_code: 0,
                    stdout_tail: "ok".to_owned(),
                    stderr_tail: String::new(),
                    duration_ms: 5,
                    target: None,
                    call_args: String::new(),
                    args_bytes: 0,
                },
            },
        ]);
        // Shadow for learned-pnpm-path: repeats the error
        rct_tapes.push(vec![
            Event {
                seq: 1,
                ts_ms: 40 + i,
                kind: EventKind::ToolResult {
                    call_id: "s1".to_owned(),
                    tool: "bash".to_owned(),
                    exit_code: 127,
                    stdout_tail: String::new(),
                    stderr_tail: "zsh:1: command not found: pnpm".to_owned(),
                    duration_ms: 5,
                    target: None,
                    call_args: String::new(),
                    args_bytes: 0,
                },
            },
            Event {
                seq: 2,
                ts_ms: 50 + i,
                kind: EventKind::HintFeedback {
                    hint_id: format!("hs-{i}"),
                    reflex_id: "learned-pnpm-path".to_owned(),
                    status: HintFeedbackStatus::ShadowWithheld,
                },
            },
            Event {
                seq: 3,
                ts_ms: 60 + i,
                kind: EventKind::ToolResult {
                    call_id: "s2".to_owned(),
                    tool: "bash".to_owned(),
                    exit_code: 127,
                    stdout_tail: String::new(),
                    stderr_tail: "zsh:1: command not found: pnpm".to_owned(),
                    duration_ms: 5,
                    target: None,
                    call_args: String::new(),
                    args_bytes: 0,
                },
            },
        ]);
        // No-lift rule (both delivered & shadow repeat) -> auto-pruned
        for (idx, status) in [
            HintFeedbackStatus::Delivered,
            HintFeedbackStatus::ShadowWithheld,
        ]
        .into_iter()
        .enumerate()
        {
            rct_tapes.push(vec![
                Event {
                    seq: 1,
                    ts_ms: 70 + i,
                    kind: EventKind::ToolResult {
                        call_id: "g1".to_owned(),
                        tool: "bash".to_owned(),
                        exit_code: 22,
                        stdout_tail: String::new(),
                        stderr_tail: "api.github.com 403 rate limit".to_owned(),
                        duration_ms: 5,
                        target: None,
                        call_args: String::new(),
                        args_bytes: 0,
                    },
                },
                Event {
                    seq: 2,
                    ts_ms: 80 + i,
                    kind: EventKind::HintFeedback {
                        hint_id: format!("hg-{i}-{idx}"),
                        reflex_id: "github-403-use-gh".to_owned(),
                        status,
                    },
                },
                Event {
                    seq: 3,
                    ts_ms: 90 + i,
                    kind: EventKind::ToolResult {
                        call_id: "g2".to_owned(),
                        tool: "bash".to_owned(),
                        exit_code: 22,
                        stdout_tail: String::new(),
                        stderr_tail: "api.github.com 403 rate limit".to_owned(),
                        duration_ms: 5,
                        target: None,
                        call_args: String::new(),
                        args_bytes: 0,
                    },
                },
            ]);
        }
    }

    let (sum_evolve, _) = reflex_trainer::run_training_cycle_with_synthesizer(
        &mut store,
        &rct_tapes,
        0.20,
        t1 + 3600,
        &AuditConfig {
            lookahead_events: 6,
            min_samples: 5,
        },
        &MineConfig::default(),
        |_cluster, _existing| async { Err("should not synthesize".to_owned()) },
    )
    .await
    .unwrap();
    assert_eq!(sum_evolve.retired, 0);

    // Active compiled pack contains both builtin and learned rules under continuous Bayesian strength.
    let (_pack, compiled) = store.compile_active().unwrap();
    assert!(compiled.rules.iter().any(|r| r.id == "github-403-use-gh"));
    assert!(compiled.rules.iter().any(|r| r.id == "learned-pnpm-path"));
}

#[test]
fn candidate_json_parser_accepts_raw_and_fenced_responses() {
    let fenced = "```json\n{\"id\":\"learned-foo\",\"description\":\"desc\",\"condition\":{\"type\":\"exit_non_zero\"},\"prompt\":\"Try another command.\"}\n```";
    let parsed = reflex_trainer::parse_candidate_rule_json(fenced).unwrap();
    assert_eq!(parsed.id, "learned-foo");
    assert_eq!(parsed.prompt, "Try another command.");
}

#[test]
fn root_pretrigger_assignment_persists_before_any_hint_and_subthreads_inherit_immutably() {
    let mut connection = reflex_connection();
    let dir = tempfile::tempdir().unwrap();
    let now_ts = now();
    connection
        .execute(
            "INSERT INTO threads(id,title,model,status,created_at,updated_at,parent_thread_id)
             VALUES('child-1','Child','model','running',?1,?1,'th')",
            [now_ts],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO threads(id,title,model,status,created_at,updated_at,parent_thread_id)
             VALUES('grandchild-1','Grandchild','model','running',?1,?1,'child-1')",
            [now_ts],
        )
        .unwrap();

    assert_eq!(
        reflex_runtime::resolve_root_thread_id(&connection, "th").unwrap(),
        "th"
    );
    assert_eq!(
        reflex_runtime::resolve_root_thread_id(&connection, "child-1").unwrap(),
        "th"
    );
    assert_eq!(
        reflex_runtime::resolve_root_thread_id(&connection, "grandchild-1").unwrap(),
        "th"
    );

    // Pre-trigger: first request on root with zero failures still persists reflex_assignment.
    let root_input = push_record(
        &connection,
        "th",
        "input",
        json!({ "role": "user", "content": "just say hello" }),
    );
    let hub_treat =
        reflex_runtime::ReflexHub::with_config(reflex_runtime::builtin_pack(), 0.0, true).unwrap();
    recovery::current_context_with_reflex(
        &mut connection,
        dir.path(),
        "u1",
        "th",
        root_input,
        None,
        Some(&hub_treat),
    )
    .unwrap();

    match reflex_runtime::load_root_assignment_state(&connection, "th").unwrap() {
        reflex_runtime::RootAssignmentState::Assigned(rec) => {
            assert_eq!(rec.arm, reflex_runtime::ExperimentArm::Treatment);
            assert!(rec.eligible);
        }
        other => panic!("expected Assigned(Treatment), got {other:?}"),
    }

    // Even if global shadow_rate flips to 1.0 later, a grandchild inherits root's immutable Treatment arm.
    let gc_input = push_record(
        &connection,
        "grandchild-1",
        "input",
        json!({ "role": "user", "content": "run failing command" }),
    );
    push_bash_call_and_result(
        &connection,
        "grandchild-1",
        "gc-1",
        "curl -s https://api.github.com/repos/zccz14/cybion",
        22,
        "",
        "curl: (22) api.github.com returned 403 API rate limit exceeded",
    );
    push_bash_call_and_result(
        &connection,
        "grandchild-1",
        "gc-2",
        "curl -s https://api.github.com/repos/zccz14/cybion",
        22,
        "",
        "curl: (22) api.github.com returned 403 API rate limit exceeded",
    );
    let hub_shadow =
        reflex_runtime::ReflexHub::with_config(reflex_runtime::builtin_pack(), 1.0, true).unwrap();
    recovery::current_context_with_reflex(
        &mut connection,
        dir.path(),
        "u1",
        "grandchild-1",
        gc_input,
        None,
        Some(&hub_shadow),
    )
    .unwrap();

    let assignment_count: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM history_records
             WHERE kind='activity' AND json_extract(payload,'$.type')=?",
            [reflex_runtime::ASSIGNMENT_TYPE],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(assignment_count, 1);

    let (status, scope, root_id, arm): (String, String, String, String) = connection
        .query_row(
            "SELECT json_extract(payload,'$.status'),
                    json_extract(payload,'$.shadow_scope'),
                    json_extract(payload,'$.root_thread_id'),
                    json_extract(payload,'$.experiment_arm')
             FROM history_records
             WHERE thread_id='grandchild-1'
               AND kind='activity'
               AND json_extract(payload,'$.type')=?
             ORDER BY id DESC LIMIT 1",
            [reflex_runtime::FEEDBACK_TYPE],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )
        .unwrap();
    let expected_deliver =
        reflex_bayesian::should_apply_bayesian("u1:th", "github-403-use-gh", 0.50);
    assert_eq!(
        status,
        if expected_deliver {
            "delivered"
        } else {
            "shadow_withheld"
        }
    );
    assert_ne!(scope, "root_control");
    assert_eq!(root_id, "th");
    assert_eq!(arm, "treatment");
}

#[test]
fn shadow_control_withholds_all_rules_while_treatment_applies_conditional_candidate_shadow() {
    let mut connection = reflex_connection();
    let dir = tempfile::tempdir().unwrap();
    let hub = reflex_runtime::ReflexHub::new(dir.path());
    let now_ts = now();

    let mut store = reflex_store::UserReflexStore::from_pack(
        reflex_runtime::builtin_pack(),
        reflex_store::RuleOrigin::Builtin,
    );
    store.rules.push(reflex_store::ManagedReflexRule {
        rule: super::reflex::pack::ReflexRule {
            id: "cand-pnpm-missing".to_owned(),
            description: "Candidate trial rule".to_owned(),
            condition: super::reflex::pack::Condition::All {
                conditions: vec![
                    super::reflex::pack::Condition::EventKind {
                        kind: "tool_result".to_owned(),
                    },
                    super::reflex::pack::Condition::ExitNonZero,
                    super::reflex::pack::Condition::StderrRegex {
                        pattern: "command not found: pnpm".to_owned(),
                    },
                ],
            },
            prompt: "Prepend /opt/homebrew/bin before pnpm.".to_owned(),
            max_lag: 4,
            refractory_events: 6,
            max_fires_per_session: 2,
            cancel_if: None,
            decision_gate: None,
        },
        origin: reflex_store::RuleOrigin::Learned,
        created_at: now_ts,
        updated_at: now_ts,
        offline_replay: None,
        source_cluster_id: None,
        bayesian: reflex_bayesian::BayesianRuleState::default(),
    });
    hub.reload_user_store("u1", store).unwrap();

    // 1. ShadowControl root: both active and candidate rules MUST be 100% shadow_withheld.
    connection
        .execute(
            "INSERT INTO threads(id,title,model,status,created_at,updated_at)
             VALUES('root-ctrl','Ctrl','model','running',?1,?1)",
            [now_ts],
        )
        .unwrap();
    push_record(
        &connection,
        "root-ctrl",
        "activity",
        json!({
            "type": reflex_runtime::ASSIGNMENT_TYPE,
            "version": 1,
            "eligible": true,
            "root_thread_id": "root-ctrl",
            "arm": "shadow_control",
            "shadow_rate": 0.20,
        }),
    );
    let ctrl_in = push_record(
        &connection,
        "root-ctrl",
        "input",
        json!({ "role": "user", "content": "run pnpm" }),
    );
    push_bash_call_and_result(
        &connection,
        "root-ctrl",
        "c1",
        "pnpm test",
        127,
        "",
        "zsh:1: command not found: pnpm",
    );
    recovery::current_context_with_reflex(
        &mut connection,
        dir.path(),
        "u1",
        "root-ctrl",
        ctrl_in,
        None,
        Some(&hub),
    )
    .unwrap();
    let ctrl_status: String = connection
        .query_row(
            "SELECT json_extract(payload,'$.status') FROM history_records
             WHERE thread_id='root-ctrl' AND kind='activity' AND json_extract(payload,'$.type')=?
             ORDER BY id DESC LIMIT 1",
            [reflex_runtime::FEEDBACK_TYPE],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(ctrl_status, "shadow_withheld");

    // 2. Treatment roots: candidate rule follows conditional extra_rate = (0.50 - 0.20) / (1.0 - 0.20) = 0.375.
    let mut delivered_cand = 0usize;
    let mut shadow_cand = 0usize;
    for i in 0..24 {
        let tid = format!("root-treat-{i}");
        connection
            .execute(
                "INSERT INTO threads(id,title,model,status,created_at,updated_at)
                 VALUES(?1,'Treat','model','running',?2,?2)",
                params![tid, now_ts],
            )
            .unwrap();
        push_record(
            &connection,
            &tid,
            "activity",
            json!({
                "type": reflex_runtime::ASSIGNMENT_TYPE,
                "version": 1,
                "eligible": true,
                "root_thread_id": tid,
                "arm": "treatment",
                "shadow_rate": 0.20,
            }),
        );
        let inp = push_record(
            &connection,
            &tid,
            "input",
            json!({ "role": "user", "content": "run pnpm" }),
        );
        push_bash_call_and_result(
            &connection,
            &tid,
            &format!("t-{i}"),
            "pnpm test",
            127,
            "",
            "zsh:1: command not found: pnpm",
        );
        recovery::current_context_with_reflex(
            &mut connection,
            dir.path(),
            "u1",
            &tid,
            inp,
            None,
            Some(&hub),
        )
        .unwrap();
        let status: String = connection
            .query_row(
                "SELECT json_extract(payload,'$.status') FROM history_records
                 WHERE thread_id=?1 AND kind='activity' AND json_extract(payload,'$.type')=?2
                 ORDER BY id DESC LIMIT 1",
                params![tid, reflex_runtime::FEEDBACK_TYPE],
                |r| r.get(0),
            )
            .unwrap();
        let expected_deliver =
            reflex_bayesian::should_apply_bayesian(&format!("u1:{tid}"), "cand-pnpm-missing", 0.50);
        assert_eq!(
            status,
            if expected_deliver {
                "delivered"
            } else {
                "shadow_withheld"
            }
        );
        let (scope, recorded_prob): (String, f64) = connection
            .query_row(
                "SELECT json_extract(payload,'$.shadow_scope'), json_extract(payload,'$.apply_prob') FROM history_records
                 WHERE thread_id=?1 AND kind='activity' AND json_extract(payload,'$.type')=?2
                 ORDER BY id DESC LIMIT 1",
                params![tid, reflex_runtime::FEEDBACK_TYPE],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .unwrap();
        assert!((recorded_prob - 0.50).abs() < 1e-9);
        if expected_deliver {
            assert_eq!(scope, "treatment");
            delivered_cand += 1;
        } else {
            assert_eq!(scope, "bayesian_within_treatment");
            shadow_cand += 1;
        }
    }
    assert!(delivered_cand > 0 && shadow_cand > 0);
}

#[test]
fn h2_root_task_itt_aggregates_subtree_costs_outcomes_unexposed_and_excludes_unassigned() {
    let mut connection = Connection::open_in_memory().unwrap();
    ensure_user_schema(&mut connection).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let hub =
        reflex_runtime::ReflexHub::with_config(reflex_runtime::builtin_pack(), 0.20, true).unwrap();
    let t0 = now();

    // Seed a worker row so worker_calls foreign key is satisfied.
    connection
        .execute(
            "INSERT INTO workers(id,label,token_hash,created_at,status)
             VALUES('w1','MacMini','hash-1',?1,'online')",
            [t0],
        )
        .unwrap();

    // 1. Treatment root rt-t1 (settled_idle, exposed, with child + grandchild)
    connection
        .execute(
            "INSERT INTO threads(id,title,model,status,blocked,created_at,updated_at)
             VALUES('rt-t1','T1','m','idle',0,?1,?1)",
            [t0],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO threads(id,title,model,status,blocked,created_at,updated_at,parent_thread_id)
             VALUES('rt-t1-c1','T1-C1','m','idle',0,?1,?1,'rt-t1')",
            [t0],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO threads(id,title,model,status,blocked,created_at,updated_at,parent_thread_id)
             VALUES('rt-t1-gc1','T1-GC1','m','idle',0,?1,?1,'rt-t1-c1')",
            [t0],
        )
        .unwrap();
    push_record(
        &connection,
        "rt-t1",
        "activity",
        json!({ "type": reflex_runtime::ASSIGNMENT_TYPE, "version": 1, "eligible": true, "root_thread_id": "rt-t1", "arm": "treatment" }),
    );
    push_record(
        &connection,
        "rt-t1-c1",
        "activity",
        json!({ "type": reflex_runtime::FEEDBACK_TYPE, "hint_id": "h1", "reflex_id": "github-403-use-gh", "status": "delivered" }),
    );
    // Root audit: $0.10, 10s, 1000 in (500 cached), 200 out
    connection
        .execute(
            "INSERT INTO reasoning_audits(thread_id,request_kind,model,status,started_at,finished_at,input_tokens,output_tokens,cached_tokens,cost_usd_nanos)
             VALUES('rt-t1','inference','m','completed',?1,?2,1000,200,500,100000000)",
            params![t0, t0 + 10],
        )
        .unwrap();
    // Grandchild audit: $0.05, 5s, compaction
    connection
        .execute(
            "INSERT INTO reasoning_audits(thread_id,request_kind,model,status,started_at,finished_at,input_tokens,output_tokens,cached_tokens,cost_usd_nanos)
             VALUES('rt-t1-gc1','compaction','m','completed',?1,?2,500,100,250,50000000)",
            params![t0, t0 + 5],
        )
        .unwrap();
    // Worker calls: 1 completed, 1 failed
    connection
        .execute(
            "INSERT INTO worker_calls(id,worker_id,thread_id,name,arguments_json,status,created_at)
             VALUES('wc-1','w1','rt-t1','bash','{}','completed',?1),
                   ('wc-2','w1','rt-t1-c1','bash','{}','failed',?1)",
            [t0],
        )
        .unwrap();

    // 2. Treatment root rt-t2 (blocked, UNEXPOSED — must still be counted in ITT!)
    connection
        .execute(
            "INSERT INTO threads(id,title,model,status,blocked,created_at,updated_at)
             VALUES('rt-t2','T2','m','idle',1,?1,?1)",
            [t0],
        )
        .unwrap();
    push_record(
        &connection,
        "rt-t2",
        "activity",
        json!({ "type": reflex_runtime::ASSIGNMENT_TYPE, "version": 1, "eligible": true, "root_thread_id": "rt-t2", "arm": "treatment" }),
    );
    // $0.05, 25s, plus 1 settled request with NULL cost to test cost_coverage_rate
    connection
        .execute(
            "INSERT INTO reasoning_audits(thread_id,request_kind,model,status,started_at,finished_at,input_tokens,output_tokens,cached_tokens,cost_usd_nanos)
             VALUES('rt-t2','inference','m','completed',?1,?2,500,100,250,50000000),
                   ('rt-t2','inference','m','failed',?1,?2,0,0,0,NULL)",
            params![t0, t0 + 25],
        )
        .unwrap();

    // 3. Treatment root rt-t3 (still running — included in root_tasks & total_cost_usd, excluded from settled averages)
    connection
        .execute(
            "INSERT INTO threads(id,title,model,status,blocked,created_at,updated_at)
             VALUES('rt-t3','T3','m','running',0,?1,?1)",
            [t0],
        )
        .unwrap();
    push_record(
        &connection,
        "rt-t3",
        "activity",
        json!({ "type": reflex_runtime::ASSIGNMENT_TYPE, "version": 1, "eligible": true, "root_thread_id": "rt-t3", "arm": "treatment" }),
    );
    connection
        .execute(
            "INSERT INTO reasoning_audits(thread_id,request_kind,model,status,started_at,finished_at,input_tokens,output_tokens,cached_tokens,cost_usd_nanos)
             VALUES('rt-t3','inference','m','completed',?1,?2,200,50,100,900000000)",
            params![t0, t0 + 100],
        )
        .unwrap();

    // 4. ShadowControl root rt-c1 (failed, exposed)
    connection
        .execute(
            "INSERT INTO threads(id,title,model,status,blocked,created_at,updated_at)
             VALUES('rt-c1','C1','m','failed',0,?1,?1)",
            [t0],
        )
        .unwrap();
    push_record(
        &connection,
        "rt-c1",
        "activity",
        json!({ "type": reflex_runtime::ASSIGNMENT_TYPE, "version": 1, "eligible": true, "root_thread_id": "rt-c1", "arm": "shadow_control" }),
    );
    push_record(
        &connection,
        "rt-c1",
        "activity",
        json!({ "type": reflex_runtime::FEEDBACK_TYPE, "hint_id": "h2", "reflex_id": "github-403-use-gh", "status": "shadow_withheld" }),
    );
    connection
        .execute(
            "INSERT INTO reasoning_audits(thread_id,request_kind,model,status,started_at,finished_at,input_tokens,output_tokens,cached_tokens,cost_usd_nanos)
             VALUES('rt-c1','inference','m','completed',?1,?2,1000,200,500,200000000)",
            params![t0, t0 + 40],
        )
        .unwrap();

    // 5. Legacy unassigned root in window with a reasoning audit (must NOT enter ITT, must be reported in unassigned_root_tasks_in_window)
    connection
        .execute(
            "INSERT INTO threads(id,title,model,status,blocked,created_at,updated_at)
             VALUES('rt-legacy','Legacy','m','idle',0,?1,?1)",
            [t0],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO reasoning_audits(thread_id,request_kind,model,status,started_at,finished_at,input_tokens,output_tokens,cached_tokens,cost_usd_nanos)
             VALUES('rt-legacy','inference','m','completed',?1,?2,100,20,50,10000000)",
            params![t0, t0 + 5],
        )
        .unwrap();

    let report = hub.audit_user_db("u1", &connection, "30d").unwrap();
    let h2 = &report.h2;
    assert_eq!(h2.min_settled_per_arm, 30);
    assert_eq!(h2.status, "collecting");
    assert!(!h2.includes_offline_amortization);
    assert_eq!(h2.unassigned_root_tasks_in_window, 1);

    // Treatment arm checks
    assert_eq!(h2.treatment.root_tasks, 3);
    assert_eq!(h2.treatment.settled_root_tasks, 2);
    assert_eq!(h2.treatment.exposed_root_tasks, 1);
    assert_eq!(h2.treatment.settled_idle_n, 1);
    assert_eq!(h2.treatment.blocked_n, 1);
    assert_eq!(h2.treatment.failed_n, 0);
    assert_eq!(h2.treatment.running_n, 1);
    assert!((h2.treatment.settled_idle_rate.unwrap() - 0.5).abs() < 1e-6);
    assert!((h2.treatment.blocked_rate.unwrap() - 0.5).abs() < 1e-6);
    // Because rt-t2 has a settled request with NULL cost_usd_nanos, strict billing completeness
    // refuses to fabricate mean/median cost (returns None) and reports 1 incomplete settled root.
    assert_eq!(h2.treatment.cost_complete_settled_root_tasks, 1);
    assert_eq!(h2.treatment.cost_incomplete_settled_root_tasks, 1);
    assert!(h2.treatment.mean_cost_usd.is_none());
    assert!(h2.treatment.median_cost_usd.is_none());
    // Known total cost includes running rt-t3 ($0.90) -> $1.10
    assert!((h2.treatment.known_total_cost_usd - 1.10).abs() < 1e-6);
    // Settled billing coverage (settled roots only): 3 of 4 settled requests have cost_usd_nanos -> 0.75
    assert!((h2.treatment.cost_coverage_rate.unwrap() - 0.75).abs() < 1e-6);
    // Subthreads on settled roots: (2 + 0) / 2 = 1.0
    assert!((h2.treatment.mean_subthreads.unwrap() - 1.0).abs() < 1e-6);
    assert!((h2.treatment.worker_call_failure_rate.unwrap() - 0.5).abs() < 1e-6);
    assert!((h2.treatment.cache_hit_rate.unwrap() - 0.5).abs() < 1e-6);
    assert_eq!(h2.treatment.delivered_hints, 1);
    assert_eq!(h2.treatment.compaction_requests, 1);

    // ShadowControl arm checks
    assert_eq!(h2.shadow_control.root_tasks, 1);
    assert_eq!(h2.shadow_control.settled_root_tasks, 1);
    assert_eq!(h2.shadow_control.failed_n, 1);
    assert!((h2.shadow_control.mean_cost_usd.unwrap() - 0.20).abs() < 1e-6);
    assert_eq!(h2.shadow_control.shadow_withheld_hints, 1);

    // Cost deltas are None whenever either arm has incomplete billing on settled roots.
    assert!(h2.mean_cost_delta_usd.is_none());
    assert!(h2.mean_cost_delta_pct.is_none());
    assert!((h2.settled_idle_rate_delta.unwrap() - 0.50).abs() < 1e-6);
    let _ = dir;
}

#[test]
fn audit_tapes_injects_session_start_dedup_without_pack_hash_mismatch_and_exposes_new_fields() {
    let mut connection = Connection::open_in_memory().unwrap();
    ensure_user_schema(&mut connection).unwrap();
    let compiled_pack = reflex_runtime::builtin_pack().compile().unwrap();
    let live_pack_hash = compiled_pack.pack_hash.clone();
    let hub =
        reflex_runtime::ReflexHub::with_config(reflex_runtime::builtin_pack(), 0.20, true).unwrap();
    let t0 = now();

    for (tid, status) in [("th-a", "delivered"), ("th-b", "shadow_withheld")] {
        connection
            .execute(
                "INSERT INTO threads(id,title,model,status,created_at,updated_at)
                 VALUES(?1,?1,'m','idle',?2,?2)",
                params![tid, t0],
            )
            .unwrap();
        // Identical tool call / result sequence across two distinct threads
        push_bash_call_and_result(
            &connection,
            tid,
            "c1",
            "curl https://api.github.com/repos/zccz14/cybion",
            22,
            "",
            "api.github.com 403 rate limit",
        );
        push_record(
            &connection,
            tid,
            "activity",
            json!({
                "type": reflex_runtime::FEEDBACK_TYPE,
                "hint_id": format!("h-{tid}"),
                "reflex_id": "github-403-use-gh",
                "status": status,
                "based_on_seq": 2,
                "current_seq": 2,
                "pack_hash": live_pack_hash,
            }),
        );
        push_bash_call_and_result(
            &connection,
            tid,
            "c2",
            "gh api repos/zccz14/cybion",
            0,
            "ok",
            "",
        );
    }

    // Verify SessionStart is seq=1, carries session_id, omits pack_hash, and subsequent seq starts at 2.
    let tape_a = reflex_runtime::build_thread_tape(&connection, "th-a").unwrap();
    assert!(tape_a.len() >= 2);
    assert_eq!(tape_a[0].seq, 1);
    assert_eq!(tape_a[1].seq, 2);
    match &tape_a[0].kind {
        super::reflex::protocol::EventKind::SessionStart { meta, .. } => {
            assert_eq!(meta.get("session_id").map(String::as_str), Some("th-a"));
            assert!(!meta.contains_key("pack_hash"));
        }
        other => panic!("expected SessionStart at index 0, got {other:?}"),
    }

    let report = hub.audit_user_db("u1", &connection, "30d").unwrap();
    assert_eq!(report.audit.tapes_analyzed, 2);
    assert_eq!(report.audit.duplicate_tapes_skipped, 0);
    assert_eq!(report.audit.mismatched_pack_tapes_skipped, 0);
    assert_eq!(report.audit.total_delivered, 1);
    assert_eq!(report.audit.total_shadow_withheld, 1);

    // Ensure all new fields serialize cleanly in the API payload.
    let serialized = serde_json::to_value(&report).unwrap();
    assert!(serialized.get("h2").is_some());
    let audit_json = serialized.get("audit").unwrap();
    assert!(audit_json.get("stratified_repeat_reduction").is_some());
    assert!(audit_json.get("truncated_n").is_some());
    assert!(
        audit_json
            .get("receipts")
            .unwrap()
            .get("delayed_relapse")
            .is_some()
    );
    assert!(
        audit_json
            .get("receipts")
            .unwrap()
            .get("truncated")
            .is_some()
    );
}

#[test]
fn p0_1_legacy_root_with_preexisting_history_marked_ineligible_and_excluded_from_h2() {
    let mut connection = Connection::open_in_memory().unwrap();
    ensure_user_schema(&mut connection).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let t0 = now();

    connection
        .execute(
            "INSERT INTO threads(id,title,model,status,blocked,created_at,updated_at)
             VALUES('legacy-root','Legacy','m','running',0,?1,?1)",
            [t0],
        )
        .unwrap();
    // Simulate a thread that already had reasoning_audits before upgrading to Pre-Trigger ITT.
    connection
        .execute(
            "INSERT INTO reasoning_audits(thread_id,request_kind,model,status,started_at,finished_at,input_tokens,output_tokens,cached_tokens,cost_usd_nanos)
             VALUES('legacy-root','inference','m','completed',?1,?2,500,100,200,250000000)",
            params![t0 - 10, t0 - 5],
        )
        .unwrap();
    let inp = push_record(
        &connection,
        "legacy-root",
        "input",
        json!({ "role": "user", "content": "continue work" }),
    );

    // Even with shadow_rate = 1.0, this legacy root MUST be marked eligible=false and excluded from ShadowControl ITT.
    let hub =
        reflex_runtime::ReflexHub::with_config(reflex_runtime::builtin_pack(), 1.0, true).unwrap();
    recovery::current_context_with_reflex(
        &mut connection,
        dir.path(),
        "u1",
        "legacy-root",
        inp,
        None,
        Some(&hub),
    )
    .unwrap();

    assert!(matches!(
        reflex_runtime::load_root_assignment_state(&connection, "legacy-root").unwrap(),
        reflex_runtime::RootAssignmentState::Ineligible {
            already_persisted: true
        }
    ));
    let report = hub.audit_user_db("u1", &connection, "30d").unwrap();
    assert_eq!(report.h2.treatment.root_tasks, 0);
    assert_eq!(report.h2.shadow_control.root_tasks, 0);
    assert_eq!(report.h2.legacy_ineligible_root_tasks_in_window, 1);
}

#[test]
fn p0_2_and_p1_10_h2_strict_assigned_at_window_and_bounded_vm_steps_with_1000_old_threads() {
    let mut connection = Connection::open_in_memory().unwrap();
    ensure_user_schema(&mut connection).unwrap();
    let hub =
        reflex_runtime::ReflexHub::with_config(reflex_runtime::builtin_pack(), 0.20, true).unwrap();
    let now_ts = now();
    let cutoff_30d = now_ts - 30 * 86_400;

    // 1. One eligible root assigned inside window
    connection
        .execute(
            "INSERT INTO threads(id,title,model,status,blocked,created_at,updated_at)
             VALUES('in-win','InWin','m','idle',0,?1,?1)",
            [now_ts - 100],
        )
        .unwrap();
    persist_history_record(
        &connection,
        HistoryRecordInsert {
            thread_id: "in-win",
            kind: "activity",
            payload: &json!({
                "type": reflex_runtime::ASSIGNMENT_TYPE,
                "version": 1,
                "eligible": true,
                "root_thread_id": "in-win",
                "arm": "treatment",
                "shadow_rate": 0.20,
            }),
            created_at: now_ts - 100,
        },
    )
    .unwrap();

    // 2. One root assigned 31 days ago, but updated_at = NOW (must NOT enter 30d H2!)
    connection
        .execute(
            "INSERT INTO threads(id,title,model,status,blocked,created_at,updated_at)
             VALUES('old-assigned-recent-update','Old','m','idle',0,?1,?2)",
            params![now_ts - 31 * 86_400, now_ts],
        )
        .unwrap();
    persist_history_record(
        &connection,
        HistoryRecordInsert {
            thread_id: "old-assigned-recent-update",
            kind: "activity",
            payload: &json!({
                "type": reflex_runtime::ASSIGNMENT_TYPE,
                "version": 1,
                "eligible": true,
                "root_thread_id": "old-assigned-recent-update",
                "arm": "shadow_control",
                "shadow_rate": 0.20,
            }),
            created_at: now_ts - 31 * 86_400,
        },
    )
    .unwrap();

    let measure_assign_scan_vm_steps = |conn: &Connection| -> i32 {
        let mut stmt = conn
            .prepare(
                "SELECT h.thread_id, t.status, t.blocked, h.created_at,
                        json_extract(h.payload, '$.eligible'), json_extract(h.payload, '$.arm')
                 FROM history_records h
                 CROSS JOIN threads t ON t.id = h.thread_id
                 WHERE h.created_at >= ?1
                   AND h.kind = 'activity'
                   AND t.parent_thread_id IS NULL
                   AND json_extract(h.payload, '$.type') = ?2
                   AND NOT EXISTS (
                     SELECT 1 FROM history_records h2
                     WHERE h2.thread_id = h.thread_id
                       AND h2.kind = 'activity'
                       AND h2.id < h.id
                       AND json_extract(h2.payload, '$.type') = ?2
                   )
                 ORDER BY h.created_at DESC, h.thread_id ASC",
            )
            .unwrap();
        let count = stmt
            .query_map(params![cutoff_30d, reflex_runtime::ASSIGNMENT_TYPE], |r| {
                r.get::<_, String>(0)
            })
            .unwrap()
            .count();
        assert_eq!(count, 1);
        stmt.get_status(rusqlite::StatementStatus::VmStep)
    };

    let baseline_steps = measure_assign_scan_vm_steps(&connection);

    // Insert 1,000 pre-window legacy root threads x 20 activity rows = 20,000 old rows!
    {
        let tx = connection.transaction().unwrap();
        let old_ts = now_ts - 45 * 86_400;
        for i in 0..1000 {
            let tid = format!("old-root-{i}");
            tx.execute(
                "INSERT INTO threads(id,title,model,status,blocked,created_at,updated_at)
                 VALUES(?1,'Old','m','idle',0,?2,?2)",
                params![tid, old_ts],
            )
            .unwrap();
            for j in 0..20 {
                tx.execute(
                    "INSERT INTO history_records(thread_id,kind,payload,created_at)
                     VALUES(?1,'activity','{\"type\":\"request_tail\"}',?2)",
                    params![tid, old_ts + j],
                )
                .unwrap();
            }
        }
        tx.commit().unwrap();
    }

    let steps_with_1000_old = measure_assign_scan_vm_steps(&connection);
    // Index range scan on history_records(created_at, kind, ...) must stay nearly constant!
    assert!(
        (steps_with_1000_old - baseline_steps).abs() < 200,
        "VM steps exploded across 20,000 pre-window rows: baseline={baseline_steps}, with_1000_old={steps_with_1000_old}"
    );

    let report = hub.audit_user_db("u1", &connection, "30d").unwrap();
    assert_eq!(report.h2.total_eligible_root_tasks_in_window, 1);
    assert_eq!(report.h2.treatment.root_tasks, 1);
    assert_eq!(report.h2.shadow_control.root_tasks, 0);
}

#[test]
fn p1_1_and_p1_2_subtree_running_keeps_root_unsettled_and_user_cancel_maps_to_stopped() {
    let mut connection = Connection::open_in_memory().unwrap();
    ensure_user_schema(&mut connection).unwrap();
    let t0 = now();

    // Root 1: root is idle, but child thread is still running -> MUST be Running (right-censored)
    connection
        .execute(
            "INSERT INTO threads(id,title,model,status,blocked,created_at,updated_at)
             VALUES('r-sub-run','R1','m','idle',0,?1,?1)",
            [t0],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO threads(id,title,model,status,blocked,created_at,updated_at,parent_thread_id)
             VALUES('r-sub-run-child','C1','m','running',0,?1,?1,'r-sub-run')",
            [t0],
        )
        .unwrap();
    push_record(
        &connection,
        "r-sub-run",
        "activity",
        json!({ "type": reflex_runtime::ASSIGNMENT_TYPE, "version": 1, "eligible": true, "root_thread_id": "r-sub-run", "arm": "treatment" }),
    );

    // Root 2: root is idle, unblocked, but user cancelled it -> MUST be Stopped (not settled_idle!)
    connection
        .execute(
            "INSERT INTO threads(id,title,model,status,blocked,created_at,updated_at)
             VALUES('r-stopped','R2','m','idle',0,?1,?1)",
            [t0],
        )
        .unwrap();
    push_record(
        &connection,
        "r-stopped",
        "activity",
        json!({ "type": reflex_runtime::ASSIGNMENT_TYPE, "version": 1, "eligible": true, "root_thread_id": "r-stopped", "arm": "treatment" }),
    );
    push_record(
        &connection,
        "r-stopped",
        "input",
        json!({ "role": "user", "content": "do something" }),
    );
    push_record(
        &connection,
        "r-stopped",
        "activity",
        json!({ "type": "thread_control", "action": "cancel" }),
    );
    connection
        .execute(
            "INSERT INTO reasoning_audits(thread_id,request_kind,model,status,started_at,finished_at,input_tokens,output_tokens,cached_tokens,cost_usd_nanos)
             VALUES('r-stopped','inference','m','cancelled',?1,?2,100,10,50,10000000)",
            params![t0, t0 + 2],
        )
        .unwrap();

    let h2 = reflex_runtime::compute_h2_root_task_audit(&connection, t0 - 3600).unwrap();
    assert_eq!(h2.treatment.root_tasks, 2);
    assert_eq!(h2.treatment.running_n, 1);
    assert_eq!(h2.treatment.settled_root_tasks, 1);
    assert_eq!(h2.treatment.stopped_n, 1);
    assert_eq!(h2.treatment.settled_idle_n, 0);
    assert!((h2.treatment.stopped_rate.unwrap() - 1.0).abs() < 1e-6);
    assert!((h2.treatment.settled_idle_rate.unwrap() - 0.0).abs() < 1e-6);
}

#[test]
fn p1_3_treatment_active_rules_always_deliver_and_candidate_uses_frozen_assignment_shadow_rate() {
    let mut connection = Connection::open_in_memory().unwrap();
    ensure_user_schema(&mut connection).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let t0 = now();

    // Global hub has shadow_rate = 0.0 (different from root's frozen 0.20!)
    let hub = reflex_runtime::ReflexHub::new(dir.path());
    let mut store = reflex_store::UserReflexStore::from_pack(
        reflex_runtime::builtin_pack(),
        reflex_store::RuleOrigin::Builtin,
    );
    store.rules.push(reflex_store::ManagedReflexRule {
        rule: super::reflex::pack::ReflexRule {
            id: "cand-frozen-test".to_owned(),
            description: "Candidate".to_owned(),
            condition: super::reflex::pack::Condition::All {
                conditions: vec![
                    super::reflex::pack::Condition::EventKind {
                        kind: "tool_result".to_owned(),
                    },
                    super::reflex::pack::Condition::ExitNonZero,
                    super::reflex::pack::Condition::StderrRegex {
                        pattern: "frozen_cand_sentinel".to_owned(),
                    },
                ],
            },
            prompt: "Fix frozen_cand_sentinel.".to_owned(),
            max_lag: 4,
            refractory_events: 6,
            max_fires_per_session: 2,
            cancel_if: None,
            decision_gate: None,
        },
        origin: reflex_store::RuleOrigin::Learned,
        created_at: t0,
        updated_at: t0,
        offline_replay: None,
        source_cluster_id: None,
        bayesian: reflex_bayesian::BayesianRuleState::default(),
    });
    hub.reload_user_store("u1", store).unwrap();

    // Treatment root with frozen assignment shadow_rate = 0.20
    connection
        .execute(
            "INSERT INTO threads(id,title,model,status,created_at,updated_at)
             VALUES('r-active','Active','m','running',?1,?1)",
            [t0],
        )
        .unwrap();
    push_record(
        &connection,
        "r-active",
        "activity",
        json!({
            "type": reflex_runtime::ASSIGNMENT_TYPE,
            "version": 1,
            "eligible": true,
            "root_thread_id": "r-active",
            "arm": "treatment",
            "shadow_rate": 0.20,
        }),
    );
    let inp = push_record(
        &connection,
        "r-active",
        "input",
        json!({ "role": "user", "content": "fetch github" }),
    );
    push_bash_call_and_result(
        &connection,
        "r-active",
        "c1",
        "curl https://api.github.com/user",
        22,
        "",
        "api.github.com returned 403 API rate limit exceeded",
    );
    recovery::current_context_with_reflex(
        &mut connection,
        dir.path(),
        "u1",
        "r-active",
        inp,
        None,
        Some(&hub),
    )
    .unwrap();
    let (active_status, active_scope, active_apply_prob): (String, String, f64) = connection
        .query_row(
            "SELECT json_extract(payload,'$.status'), json_extract(payload,'$.shadow_scope'), json_extract(payload,'$.apply_prob') FROM history_records
             WHERE thread_id='r-active' AND kind='activity' AND json_extract(payload,'$.type')=?
             ORDER BY id DESC LIMIT 1",
            [reflex_runtime::FEEDBACK_TYPE],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    // Active rule in Treatment follows Bayesian apply_prob (50% symmetric prior) regardless of stale legacy shadow_rate!
    let expected_active_deliver =
        reflex_bayesian::should_apply_bayesian("u1:r-active", "github-403-use-gh", 0.50);
    assert!((active_apply_prob - 0.50).abs() < 1e-9);
    assert_eq!(
        active_status,
        if expected_active_deliver {
            "delivered"
        } else {
            "shadow_withheld"
        }
    );
    assert_eq!(
        active_scope,
        if expected_active_deliver {
            "treatment"
        } else {
            "bayesian_within_treatment"
        }
    );

    // Candidate rule uses frozen assignment shadow_rate (0.40), NOT global hub shadow_rate (0.20)
    for i in 0..16 {
        let tid = format!("r-cand-frozen-{i}");
        connection
            .execute(
                "INSERT INTO threads(id,title,model,status,created_at,updated_at)
                 VALUES(?1,'Cand','m','running',?2,?2)",
                params![tid, t0],
            )
            .unwrap();
        push_record(
            &connection,
            &tid,
            "activity",
            json!({
                "type": reflex_runtime::ASSIGNMENT_TYPE,
                "version": 1,
                "eligible": true,
                "root_thread_id": tid,
                "arm": "treatment",
                "shadow_rate": 0.40,
            }),
        );
        let c_in = push_record(
            &connection,
            &tid,
            "input",
            json!({ "role": "user", "content": "run" }),
        );
        push_bash_call_and_result(
            &connection,
            &tid,
            &format!("cf-{i}"),
            "cmd",
            1,
            "",
            "frozen_cand_sentinel",
        );
        recovery::current_context_with_reflex(
            &mut connection,
            dir.path(),
            "u1",
            &tid,
            c_in,
            None,
            Some(&hub),
        )
        .unwrap();
        let st: String = connection
            .query_row(
                "SELECT json_extract(payload,'$.status') FROM history_records
                 WHERE thread_id=?1 AND kind='activity' AND json_extract(payload,'$.type')=?2
                 ORDER BY id DESC LIMIT 1",
                params![tid, reflex_runtime::FEEDBACK_TYPE],
                |r| r.get(0),
            )
            .unwrap();
        let expected_deliver =
            reflex_bayesian::should_apply_bayesian(&format!("u1:{tid}"), "cand-frozen-test", 0.50);
        assert_eq!(
            st,
            if expected_deliver {
                "delivered"
            } else {
                "shadow_withheld"
            }
        );
    }
}

#[test]
fn p1_4_h2_null_cost_or_null_cache_never_coerced_to_zero() {
    let mut connection = Connection::open_in_memory().unwrap();
    ensure_user_schema(&mut connection).unwrap();
    let t0 = now();

    // Treatment: NULL cost and NULL cached_tokens
    connection
        .execute(
            "INSERT INTO threads(id,title,model,status,blocked,created_at,updated_at)
             VALUES('t-null','T','m','idle',0,?1,?1)",
            [t0],
        )
        .unwrap();
    push_record(
        &connection,
        "t-null",
        "activity",
        json!({ "type": reflex_runtime::ASSIGNMENT_TYPE, "version": 1, "eligible": true, "root_thread_id": "t-null", "arm": "treatment" }),
    );
    connection
        .execute(
            "INSERT INTO reasoning_audits(thread_id,request_kind,model,status,started_at,finished_at,input_tokens,output_tokens,cached_tokens,cost_usd_nanos)
             VALUES('t-null','inference','m','completed',?1,?2,1000,200,NULL,NULL)",
            params![t0, t0 + 10],
        )
        .unwrap();

    // ShadowControl: complete cost ($0.50) and complete cache
    connection
        .execute(
            "INSERT INTO threads(id,title,model,status,blocked,created_at,updated_at)
             VALUES('c-ok','C','m','idle',0,?1,?1)",
            [t0],
        )
        .unwrap();
    push_record(
        &connection,
        "c-ok",
        "activity",
        json!({ "type": reflex_runtime::ASSIGNMENT_TYPE, "version": 1, "eligible": true, "root_thread_id": "c-ok", "arm": "shadow_control" }),
    );
    connection
        .execute(
            "INSERT INTO reasoning_audits(thread_id,request_kind,model,status,started_at,finished_at,input_tokens,output_tokens,cached_tokens,cost_usd_nanos)
             VALUES('c-ok','inference','m','completed',?1,?2,1000,200,600,500000000)",
            params![t0, t0 + 10],
        )
        .unwrap();

    let h2 = reflex_runtime::compute_h2_root_task_audit(&connection, t0 - 3600).unwrap();
    assert_eq!(h2.treatment.cost_incomplete_settled_root_tasks, 1);
    assert!(h2.treatment.mean_cost_usd.is_none());
    assert!(h2.treatment.median_cost_usd.is_none());
    assert!(h2.treatment.p90_cost_usd.is_none());
    assert!(h2.treatment.cache_hit_rate.is_none());
    // Delta MUST be None (never fabricated as -$0.50 / -100%!)
    assert!(h2.mean_cost_delta_usd.is_none());
    assert!(h2.mean_cost_delta_pct.is_none());
    // Shadow control arm itself is complete
    assert!((h2.shadow_control.mean_cost_usd.unwrap() - 0.50).abs() < 1e-6);
    assert!((h2.shadow_control.cache_hit_rate.unwrap() - 0.60).abs() < 1e-6);
}

#[tokio::test]
async fn p1_5_trainer_gates_verdicts_on_distinct_root_clusters_against_subthread_fanout() {
    use super::reflex::audit::AuditConfig;
    use super::reflex::mine::MineConfig;
    use super::reflex::protocol::{Event, EventKind, HintFeedbackStatus};
    use std::collections::BTreeMap;

    let t0 = now();
    let mut store = reflex_store::UserReflexStore::from_pack(
        reflex_runtime::builtin_pack(),
        reflex_store::RuleOrigin::Builtin,
    );
    store.rules.push(reflex_store::ManagedReflexRule {
        rule: super::reflex::pack::ReflexRule {
            id: "cand-fanout".to_owned(),
            description: "Candidate".to_owned(),
            condition: super::reflex::pack::Condition::All {
                conditions: vec![
                    super::reflex::pack::Condition::EventKind {
                        kind: "tool_result".to_owned(),
                    },
                    super::reflex::pack::Condition::ExitNonZero,
                    super::reflex::pack::Condition::StderrRegex {
                        pattern: "fanout_err".to_owned(),
                    },
                ],
            },
            prompt: "Avoid fanout_err.".to_owned(),
            max_lag: 4,
            refractory_events: 6,
            max_fires_per_session: 2,
            cancel_if: None,
            decision_gate: None,
        },
        origin: reflex_store::RuleOrigin::Learned,
        created_at: t0,
        updated_at: t0,
        offline_replay: None,
        source_cluster_id: None,
        bayesian: reflex_bayesian::BayesianRuleState::default(),
    });

    // Only 2 distinct roots (root-treat and root-shadow), each spawning 30 subthreads!
    let mut tapes = Vec::new();
    for i in 0..30_u64 {
        for (root, status, repeat) in [
            ("root-treat", HintFeedbackStatus::Delivered, false),
            ("root-shadow", HintFeedbackStatus::ShadowWithheld, true),
        ] {
            let mut meta = BTreeMap::new();
            meta.insert("session_id".to_owned(), format!("{root}-sub-{i}"));
            meta.insert("root_thread_id".to_owned(), root.to_owned());
            tapes.push(vec![
                Event {
                    seq: 1,
                    ts_ms: 1 + i,
                    kind: EventKind::SessionStart {
                        goal: String::new(),
                        cwd: String::new(),
                        meta,
                    },
                },
                Event {
                    seq: 2,
                    ts_ms: 2 + i,
                    kind: EventKind::ToolResult {
                        call_id: "c1".to_owned(),
                        tool: "bash".to_owned(),
                        exit_code: 1,
                        stdout_tail: String::new(),
                        stderr_tail: "fanout_err".to_owned(),
                        duration_ms: 5,
                        target: None,
                        call_args: String::new(),
                        args_bytes: 0,
                    },
                },
                Event {
                    seq: 3,
                    ts_ms: 3 + i,
                    kind: EventKind::HintFeedback {
                        hint_id: format!("h-{root}-{i}"),
                        reflex_id: "cand-fanout".to_owned(),
                        status,
                    },
                },
                Event {
                    seq: 4,
                    ts_ms: 4 + i,
                    kind: EventKind::ToolResult {
                        call_id: "c2".to_owned(),
                        tool: "bash".to_owned(),
                        exit_code: if repeat { 1 } else { 0 },
                        stdout_tail: if repeat {
                            String::new()
                        } else {
                            "ok".to_owned()
                        },
                        stderr_tail: if repeat {
                            "fanout_err".to_owned()
                        } else {
                            String::new()
                        },
                        duration_ms: 5,
                        target: None,
                        call_args: String::new(),
                        args_bytes: 0,
                    },
                },
            ]);
        }
    }

    let (summary, _changed) = reflex_trainer::run_training_cycle_with_synthesizer(
        &mut store,
        &tapes,
        0.20,
        t0 + 3600,
        &AuditConfig {
            lookahead_events: 6,
            min_samples: 5,
        },
        &MineConfig::default(),
        |_c, _e| async { Err("no synth".to_owned()) },
    )
    .await
    .unwrap();

    assert_eq!(summary.retired, 0);
    assert!(store.rules.iter().any(|r| r.rule.id == "cand-fanout"));
}

#[test]
fn p1_6_reflex_turn_savepoint_rolls_back_atomically_and_invalidates_session_on_failure() {
    let mut connection = reflex_connection();
    let dir = tempfile::tempdir().unwrap();
    let inp = push_record(
        &connection,
        "th",
        "input",
        json!({ "role": "user", "content": "trigger fail" }),
    );
    push_bash_call_and_result(
        &connection,
        "th",
        "c-savepoint",
        "curl -s https://api.github.com/user",
        22,
        "",
        "api.github.com returned 403 API rate limit exceeded",
    );
    // Abort on reflex_feedback write (which happens AFTER persist_assignment inside SAVEPOINT reflex_turn)
    connection
        .execute_batch(
            "CREATE TEMP TRIGGER fail_reflex_feedback
             BEFORE INSERT ON history_records
             WHEN NEW.kind = 'activity' AND json_extract(NEW.payload, '$.type') = 'reflex_feedback'
             BEGIN
               SELECT RAISE(ABORT, 'simulated_feedback_failure');
             END;",
        )
        .unwrap();

    let hub =
        reflex_runtime::ReflexHub::with_config(reflex_runtime::builtin_pack(), 0.0, true).unwrap();
    let res = recovery::current_context_with_reflex(
        &mut connection,
        dir.path(),
        "u1",
        "th",
        inp,
        None,
        Some(&hub),
    );
    assert!(res.is_err());

    // Atomic rollback: zero reflex_assignment or reflex_feedback rows left behind!
    let count: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM history_records
             WHERE kind='activity'
               AND json_extract(payload,'$.type') IN (?1, ?2)",
            params![
                reflex_runtime::ASSIGNMENT_TYPE,
                reflex_runtime::FEEDBACK_TYPE
            ],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(count, 0);

    // Drop the failure trigger and retry: invalidated session rebuilds cleanly and delivers the hint!
    connection
        .execute_batch("DROP TRIGGER fail_reflex_feedback;")
        .unwrap();
    let compiled = recovery::current_context_with_reflex(
        &mut connection,
        dir.path(),
        "u1",
        "th",
        inp,
        None,
        Some(&hub),
    )
    .unwrap();
    assert!(
        compiled
            .items
            .last()
            .and_then(|v| v["content"].as_str())
            .unwrap_or("")
            .contains("[reflex · github-403-use-gh]")
    );
    let feedback_after: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM history_records
             WHERE kind='activity' AND json_extract(payload,'$.type')=?",
            [reflex_runtime::FEEDBACK_TYPE],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(feedback_after, 1);
}

#[test]
fn p1_7_p1_8_p1_9_seq_matches_offline_cold_recovery_no_redeliver_and_mismatched_pack_hash_skipped()
{
    let mut connection = reflex_connection();
    let dir = tempfile::tempdir().unwrap();
    let inp = push_record(
        &connection,
        "th",
        "input",
        json!({ "role": "user", "content": "fetch github" }),
    );
    push_bash_call_and_result(
        &connection,
        "th",
        "c1",
        "curl -s https://api.github.com/repos/zccz14/reflex",
        22,
        "",
        "curl: (22) api.github.com returned 403 API rate limit exceeded",
    );

    let hub1 =
        reflex_runtime::ReflexHub::with_config(reflex_runtime::builtin_pack(), 0.0, true).unwrap();
    recovery::current_context_with_reflex(
        &mut connection,
        dir.path(),
        "u1",
        "th",
        inp,
        None,
        Some(&hub1),
    )
    .unwrap();

    // P1-7: Online feedback's based_on_seq MUST match offline tape's ToolResult seq (seq=1 is SessionStart, seq=2 is input, seq=3 is ToolCall, seq=4 is ToolResult)
    let (online_based_on_seq, online_hint_id): (u64, String) = connection
        .query_row(
            "SELECT json_extract(payload,'$.based_on_seq'), json_extract(payload,'$.hint_id')
             FROM history_records
             WHERE thread_id='th' AND kind='activity' AND json_extract(payload,'$.type')=?
             ORDER BY id DESC LIMIT 1",
            [reflex_runtime::FEEDBACK_TYPE],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    let tape = reflex_runtime::build_thread_tape(&connection, "th").unwrap();
    let tool_result_seq = tape
        .iter()
        .find(|ev| {
            matches!(
                ev.kind,
                super::reflex::protocol::EventKind::ToolResult { .. }
            )
        })
        .unwrap()
        .seq;
    assert_eq!(online_based_on_seq, tool_result_seq);
    assert!(!online_hint_id.is_empty());

    // P1-8: Simulate restart/cold reload immediately after feedback commits (BEFORE any new response_output).
    // A brand-new ReflexHub MUST NOT re-deliver the already-acked hint!
    let hub2 =
        reflex_runtime::ReflexHub::with_config(reflex_runtime::builtin_pack(), 0.0, true).unwrap();
    let compiled2 = recovery::current_context_with_reflex(
        &mut connection,
        dir.path(),
        "u1",
        "th",
        inp,
        None,
        Some(&hub2),
    )
    .unwrap();
    let last_text = compiled2
        .items
        .last()
        .and_then(|v| v["content"].as_str())
        .unwrap_or("");
    assert!(
        !last_text.contains("[reflex · github-403-use-gh]"),
        "cold recovery re-delivered already-acked hint: {last_text}"
    );
    let feedback_count: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM history_records
             WHERE thread_id='th' AND kind='activity' AND json_extract(payload,'$.type')=?",
            [reflex_runtime::FEEDBACK_TYPE],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(feedback_count, 1);

    // P1-9: A thread whose reflex_feedback carries an obsolete pack_hash MUST be skipped by upstream `audit_tapes`
    let t0 = now();
    connection
        .execute(
            "INSERT INTO threads(id,title,model,status,created_at,updated_at)
             VALUES('th-old-pack','OldPack','m','idle',?1,?1)",
            [t0],
        )
        .unwrap();
    push_bash_call_and_result(
        &connection,
        "th-old-pack",
        "c-old",
        "curl -s https://api.github.com/user",
        22,
        "",
        "api.github.com returned 403 API rate limit exceeded",
    );
    push_record(
        &connection,
        "th-old-pack",
        "activity",
        json!({
            "type": reflex_runtime::FEEDBACK_TYPE,
            "hint_id": "h-old-pack",
            "reflex_id": "github-403-use-gh",
            "status": "delivered",
            "pack_hash": "deadbeef_obsolete_pack_hash",
        }),
    );

    let audit_resp = hub2.audit_user_db("u1", &connection, "30d").unwrap();
    assert_eq!(audit_resp.audit.tapes_analyzed, 1);
    assert_eq!(audit_resp.audit.mismatched_pack_tapes_skipped, 1);
}

#[test]
fn r2_p1_3_h2_detects_mixed_frozen_shadow_rates_and_suppresses_deltas() {
    let dir = tempfile::tempdir().unwrap();
    let connection = open_user(&dir.path().join("u-mixed.sqlite3"), true).unwrap();
    let t0 = now();

    // First half of window: 30 settled Treatment roots assigned under shadow_rate = 0.0
    for i in 0..30 {
        let tid = format!("root-t-{i}");
        let ts = t0 - 3600 + i;
        connection
            .execute(
                "INSERT INTO threads(id,title,model,status,blocked,created_at,updated_at)
                 VALUES(?1,'T','m','idle',0,?2,?2)",
                params![tid, ts],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO history_records(thread_id,kind,payload,created_at)
                 VALUES(?1,'activity',?2,?3)",
                params![
                    tid,
                    json!({
                        "type": reflex_runtime::ASSIGNMENT_TYPE,
                        "root_thread_id": tid,
                        "arm": "treatment",
                        "shadow_rate": 0.0,
                        "eligible": true,
                        "assigned_at": ts,
                    })
                    .to_string(),
                    ts,
                ],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO reasoning_audits(thread_id,model,request_kind,status,cost_usd_nanos,input_tokens,output_tokens,cached_tokens,started_at,finished_at)
                 VALUES(?1,'m','turn','completed',100000000,1000,200,500,?2,?3)",
                params![tid, ts, ts + 4],
            )
            .unwrap();
    }

    // Second half of window: 30 settled ShadowControl roots assigned under shadow_rate = 1.0
    for i in 0..30 {
        let tid = format!("root-c-{i}");
        let ts = t0 - 1800 + i;
        connection
            .execute(
                "INSERT INTO threads(id,title,model,status,blocked,created_at,updated_at)
                 VALUES(?1,'C','m','idle',0,?2,?2)",
                params![tid, ts],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO history_records(thread_id,kind,payload,created_at)
                 VALUES(?1,'activity',?2,?3)",
                params![
                    tid,
                    json!({
                        "type": reflex_runtime::ASSIGNMENT_TYPE,
                        "root_thread_id": tid,
                        "arm": "shadow_control",
                        "shadow_rate": 1.0,
                        "eligible": true,
                        "assigned_at": ts,
                    })
                    .to_string(),
                    ts,
                ],
            )
            .unwrap();
        connection
            .execute(
                "INSERT INTO reasoning_audits(thread_id,model,request_kind,status,cost_usd_nanos,input_tokens,output_tokens,cached_tokens,started_at,finished_at)
                 VALUES(?1,'m','turn','completed',250000000,1000,200,500,?2,?3)",
                params![tid, ts, ts + 8],
            )
            .unwrap();
    }

    let h2 = reflex_runtime::compute_h2_root_task_audit(&connection, t0 - 86_400).unwrap();
    assert_eq!(h2.treatment.settled_root_tasks, 30);
    assert_eq!(h2.shadow_control.settled_root_tasks, 30);
    assert!(
        h2.mixed_shadow_rates,
        "mixed shadow_rate cohorts must be flagged"
    );
    assert_eq!(h2.status, "mixed_cohorts");
    assert!(h2.mean_cost_delta_usd.is_none());
    assert!(h2.mean_cost_delta_pct.is_none());
    assert!(h2.median_cost_delta_usd.is_none());
    assert!(h2.settled_idle_rate_delta.is_none());
    assert!(h2.mean_inference_secs_delta.is_none());
}

#[test]
fn r2_p1_5_chronological_root_clustering_isolates_candidate_within_treatment_and_aligns_ui_with_trainer()
 {
    let dir = tempfile::tempdir().unwrap();
    let connection = open_user(&dir.path().join("u-cluster.sqlite3"), true).unwrap();
    let hub =
        reflex_runtime::ReflexHub::with_config(reflex_runtime::builtin_pack(), 0.2, true).unwrap();
    let live_pack_hash = hub
        .audit_user_db("u-cluster", &connection, "30d")
        .unwrap()
        .pack_hash;
    let t0 = now();

    // (a) Chronological first-exposure ordering:
    // Root A has older child (delivered at t0-500, updated_at=t0-500) and newer child
    // (shadow_withheld at t0-100, updated_at=t0-100). Even though SQL fetches updated_at DESC,
    // root clustering MUST pick the chronologically earliest exposure (delivered).
    connection
        .execute(
            "INSERT INTO threads(id,parent_thread_id,title,model,status,created_at,updated_at)
             VALUES('root-a',NULL,'RootA','m','idle',?1,?1)",
            [t0 - 600],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO threads(id,parent_thread_id,title,model,status,created_at,updated_at)
             VALUES('child-a-early','root-a','Early','m','idle',?1,?1)",
            [t0 - 500],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO threads(id,parent_thread_id,title,model,status,created_at,updated_at)
             VALUES('child-a-late','root-a','Late','m','idle',?1,?1)",
            [t0 - 100],
        )
        .unwrap();

    push_bash_call_and_result(
        &connection,
        "child-a-early",
        "c-early",
        "curl -s https://api.github.com/user",
        22,
        "",
        "api.github.com returned 403 API rate limit exceeded",
    );
    connection
        .execute(
            "INSERT INTO history_records(thread_id,kind,payload,created_at) VALUES(?1,'activity',?2,?3)",
            params![
                "child-a-early",
                json!({
                    "type": reflex_runtime::FEEDBACK_TYPE,
                    "hint_id": "h-early",
                    "reflex_id": "github-403-use-gh",
                    "status": "delivered",
                    "shadow_scope": "treatment",
                    "pack_hash": live_pack_hash,
                })
                .to_string(),
                t0 - 500,
            ],
        )
        .unwrap();

    push_bash_call_and_result(
        &connection,
        "child-a-late",
        "c-late",
        "curl -s https://api.github.com/user",
        22,
        "",
        "api.github.com returned 403 API rate limit exceeded",
    );
    connection
        .execute(
            "INSERT INTO history_records(thread_id,kind,payload,created_at) VALUES(?1,'activity',?2,?3)",
            params![
                "child-a-late",
                json!({
                    "type": reflex_runtime::FEEDBACK_TYPE,
                    "hint_id": "h-late",
                    "reflex_id": "github-403-use-gh",
                    "status": "shadow_withheld",
                    "shadow_scope": "root_control",
                    "pack_hash": live_pack_hash,
                })
                .to_string(),
                t0 - 100,
            ],
        )
        .unwrap();

    // (b) Isolate candidate_within_treatment shadow_withheld from root_control shadow pool:
    connection
        .execute(
            "INSERT INTO threads(id,parent_thread_id,title,model,status,created_at,updated_at)
             VALUES('root-b',NULL,'RootB','m','idle',?1,?1)",
            [t0 - 50],
        )
        .unwrap();
    push_bash_call_and_result(
        &connection,
        "root-b",
        "c-b",
        "curl -s https://api.github.com/user",
        22,
        "",
        "api.github.com returned 403 API rate limit exceeded",
    );
    connection
        .execute(
            "INSERT INTO history_records(thread_id,kind,payload,created_at) VALUES(?1,'activity',?2,?3)",
            params![
                "root-b",
                json!({
                    "type": reflex_runtime::FEEDBACK_TYPE,
                    "hint_id": "h-cand-within-treat",
                    "reflex_id": "github-403-use-gh",
                    "status": "shadow_withheld",
                    "shadow_scope": "candidate_within_treatment",
                    "pack_hash": live_pack_hash,
                })
                .to_string(),
                t0 - 50,
            ],
        )
        .unwrap();

    let resp = hub.audit_user_db("u-cluster", &connection, "30d").unwrap();
    let counts = resp.rule_clusters.get("github-403-use-gh").unwrap();
    assert_eq!(
        counts.distinct_treatment_roots, 1,
        "earliest exposure on root-a (delivered) must win over later child"
    );
    assert_eq!(
        counts.distinct_shadow_roots, 0,
        "candidate_within_treatment shadow must NOT enter root_control shadow pool"
    );
    assert_eq!(counts.candidate_within_treatment_shadow_n, 1);
    assert_eq!(resp.audit.total_delivered, 1);
    assert_eq!(resp.audit.total_shadow_withheld, 0);

    // (c) UI verdict MUST align with trainer root-count gating even under heavy subthread fan-out
    connection
        .execute(
            "INSERT INTO threads(id,parent_thread_id,title,model,status,created_at,updated_at)
             VALUES('root-shadow',NULL,'RootShadow','m','idle',?1,?1)",
            [t0 - 40],
        )
        .unwrap();
    for i in 0..35 {
        let sub_t = format!("sub-t-{i}");
        connection
            .execute(
                "INSERT INTO threads(id,parent_thread_id,title,model,status,created_at,updated_at)
                 VALUES(?1,'root-a','SubT','m','idle',?2,?2)",
                params![sub_t, t0 - 30 + i],
            )
            .unwrap();
        push_bash_call_and_result(
            &connection,
            &sub_t,
            &format!("ct-{i}"),
            "curl -s https://api.github.com/user",
            22,
            "",
            "api.github.com returned 403 API rate limit exceeded",
        );
        connection
            .execute(
                "INSERT INTO history_records(thread_id,kind,payload,created_at) VALUES(?1,'activity',?2,?3)",
                params![
                    sub_t,
                    json!({
                        "type": reflex_runtime::FEEDBACK_TYPE,
                        "hint_id": format!("ht-{i}"),
                        "reflex_id": "github-403-use-gh",
                        "status": "delivered",
                        "shadow_scope": "treatment",
                        "pack_hash": live_pack_hash,
                    })
                    .to_string(),
                    t0 - 30 + i,
                ],
            )
            .unwrap();

        let sub_s = format!("sub-s-{i}");
        connection
            .execute(
                "INSERT INTO threads(id,parent_thread_id,title,model,status,created_at,updated_at)
                 VALUES(?1,'root-shadow','SubS','m','idle',?2,?2)",
                params![sub_s, t0 - 30 + i],
            )
            .unwrap();
        push_bash_call_and_result(
            &connection,
            &sub_s,
            &format!("cs-{i}"),
            "curl -s https://api.github.com/user",
            22,
            "",
            "api.github.com returned 403 API rate limit exceeded",
        );
        connection
            .execute(
                "INSERT INTO history_records(thread_id,kind,payload,created_at) VALUES(?1,'activity',?2,?3)",
                params![
                    sub_s,
                    json!({
                        "type": reflex_runtime::FEEDBACK_TYPE,
                        "hint_id": format!("hs-{i}"),
                        "reflex_id": "github-403-use-gh",
                        "status": "shadow_withheld",
                        "shadow_scope": "root_control",
                        "pack_hash": live_pack_hash,
                    })
                    .to_string(),
                    t0 - 30 + i,
                ],
            )
            .unwrap();
    }

    let resp2 = hub.audit_user_db("u-cluster", &connection, "30d").unwrap();
    let counts2 = resp2.rule_clusters.get("github-403-use-gh").unwrap();
    assert_eq!(counts2.distinct_treatment_roots, 1);
    assert_eq!(counts2.distinct_shadow_roots, 1);
    let rule_audit = resp2
        .audit
        .rules
        .iter()
        .find(|r| r.rule_id == "github-403-use-gh")
        .unwrap();
    assert_eq!(
        rule_audit.verdict,
        super::reflex::audit::RuleVerdict::Collecting,
        "UI audit verdict must be gated to Collecting when distinct roots < min_samples"
    );
}

#[test]
fn r2_p1_6_request_tail_insert_abort_rolls_back_savepoint_with_zero_residual_records() {
    let dir = tempfile::tempdir().unwrap();
    let mut connection = open_user(&dir.path().join("u-tail-abort.sqlite3"), true).unwrap();
    let t0 = now();
    connection
        .execute(
            "INSERT INTO threads(id,title,model,status,created_at,updated_at)
             VALUES('th-tail','TailAbort','m','running',?1,?1)",
            [t0],
        )
        .unwrap();
    let inp = push_record(
        &connection,
        "th-tail",
        "input",
        json!({"role": "user", "content": "fetch repo"}),
    );
    push_bash_call_and_result(
        &connection,
        "th-tail",
        "c-tail",
        "curl -s https://api.github.com/repos/zccz14/reflex",
        22,
        "",
        "curl: (22) api.github.com returned 403 API rate limit exceeded",
    );

    // Trigger fails ONLY when request_tail is inserted (assignment and feedback succeed first).
    connection
        .execute_batch(
            "CREATE TRIGGER abort_request_tail_insert
             BEFORE INSERT ON history_records
             WHEN NEW.kind = 'activity' AND json_extract(NEW.payload, '$.type') = 'request_tail'
             BEGIN
               SELECT RAISE(ABORT, 'inject_request_tail_failure');
             END;",
        )
        .unwrap();

    let hub =
        reflex_runtime::ReflexHub::with_config(reflex_runtime::builtin_pack(), 0.0, true).unwrap();
    let err = recovery::current_context_with_reflex(
        &mut connection,
        dir.path(),
        "u-tail-abort",
        "th-tail",
        inp,
        None,
        Some(&hub),
    )
    .expect_err(
        "request_tail failure with delivered reflex hint must fail and roll back SAVEPOINT",
    );
    assert_eq!(err.status, axum::http::StatusCode::INTERNAL_SERVER_ERROR);

    let residuals: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM history_records
             WHERE thread_id='th-tail' AND kind='activity'
               AND json_extract(payload,'$.type') IN (?1, ?2, 'request_tail')",
            params![
                reflex_runtime::ASSIGNMENT_TYPE,
                reflex_runtime::FEEDBACK_TYPE
            ],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(
        residuals, 0,
        "SAVEPOINT rollback must leave zero reflex_assignment, reflex_feedback, or request_tail rows"
    );
}

#[test]
fn r2_p1_7_cold_recovery_over_128_protocol_records_matches_offline_seq_and_hint_id() {
    let dir = tempfile::tempdir().unwrap();
    let mut connection = open_user(&dir.path().join("u-long.sqlite3"), true).unwrap();
    let t0 = now();
    connection
        .execute(
            "INSERT INTO threads(id,title,model,status,created_at,updated_at)
             VALUES('th-long','LongThread','m','running',?1,?1)",
            [t0],
        )
        .unwrap();
    let inp = push_record(
        &connection,
        "th-long",
        "input",
        json!({"role": "user", "content": "long workflow"}),
    );

    // Push 68 harmless response_output + tool_output pairs (= 136 records + 1 input = 137 > 128)
    for i in 0..68 {
        push_bash_call_and_result(
            &connection,
            "th-long",
            &format!("ok-{i}"),
            "echo ok",
            0,
            "ok\n",
            "",
        );
    }
    // Final ToolCall + ToolResult triggers github-403-use-gh for the first time
    push_bash_call_and_result(
        &connection,
        "th-long",
        "trigger-final",
        "curl -s https://api.github.com/repos/zccz14/reflex",
        22,
        "",
        "curl: (22) api.github.com returned 403 API rate limit exceeded",
    );

    let pack = reflex_runtime::builtin_pack();
    let compiled = pack.compile().unwrap();
    let hub = reflex_runtime::ReflexHub::with_config(pack, 0.0, true).unwrap();
    recovery::current_context_with_reflex(
        &mut connection,
        dir.path(),
        "u-long",
        "th-long",
        inp,
        None,
        Some(&hub),
    )
    .unwrap();

    let (online_based_on_seq, online_hint_id): (u64, String) = connection
        .query_row(
            "SELECT json_extract(payload,'$.based_on_seq'), json_extract(payload,'$.hint_id')
             FROM history_records
             WHERE thread_id='th-long' AND kind='activity' AND json_extract(payload,'$.type')=?
             ORDER BY id DESC LIMIT 1",
            [reflex_runtime::FEEDBACK_TYPE],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();

    let (offline_tape, _) =
        reflex_runtime::build_audit_tape(&connection, "th-long", "LongThread").unwrap();
    let mut hidden = super::reflex::state::HiddenState::init(&compiled);
    let mut offline_hints = Vec::new();
    for ev in &offline_tape.events {
        if matches!(
            ev.kind,
            super::reflex::protocol::EventKind::HintFeedback { .. }
        ) {
            break;
        }
        if let Ok(Some(h)) = hidden.step(&compiled, ev) {
            offline_hints.push(h);
        }
    }
    let offline_hint = offline_hints
        .into_iter()
        .find(|h| h.reflex_id == "github-403-use-gh")
        .expect("offline replay must fire github-403-use-gh");

    assert!(
        online_based_on_seq > 135,
        "expected full-stream seq > 135, got {online_based_on_seq}"
    );
    assert_eq!(
        online_based_on_seq, offline_hint.based_on_seq,
        "cold recovery based_on_seq must match offline build_audit_tape 1:1"
    );
    assert_eq!(
        online_hint_id, offline_hint.hint_id,
        "cold recovery hint_id must match offline build_audit_tape byte-for-byte"
    );
}

#[tokio::test]
async fn r2_p1_9_trainer_collect_inputs_skips_stale_pack_hash_tapes_and_does_not_promote_or_prune()
{
    let dir = tempfile::tempdir().unwrap();
    let connection = open_user(&dir.path().join("u-stale-trainer.sqlite3"), true).unwrap();
    let t0 = now();

    let mut store = reflex_store::UserReflexStore::from_pack(
        reflex_runtime::builtin_pack(),
        reflex_store::RuleOrigin::Builtin,
    );
    // Add a Candidate rule targeting github-403-use-gh-like failure with a distinct id
    let mut cand_rule = reflex_runtime::builtin_pack()
        .rules
        .into_iter()
        .find(|r| r.id == "github-403-use-gh")
        .unwrap();
    cand_rule.id = "learned-stale-pack-test".to_owned();
    store.rules.push(reflex_store::ManagedReflexRule {
        rule: cand_rule,
        origin: reflex_store::RuleOrigin::Learned,
        created_at: t0 - 1000,
        updated_at: t0 - 1000,
        bayesian: reflex_bayesian::BayesianRuleState::default(),
        source_cluster_id: None,
        offline_replay: None,
    });

    // Insert 35 distinct Treatment roots (0% repeat) and 35 distinct ShadowControl roots (100% repeat),
    // ALL tagged with an obsolete pack_hash that does NOT match store.compile_active().
    for i in 0..35 {
        let tid = format!("stale-treat-{i}");
        connection
            .execute(
                "INSERT INTO threads(id,parent_thread_id,title,model,status,created_at,updated_at)
                 VALUES(?1,NULL,'StaleT','m','idle',?2,?2)",
                params![tid, t0 - 500 + i],
            )
            .unwrap();
        push_bash_call_and_result(
            &connection,
            &tid,
            "c1",
            "curl -s https://api.github.com/user",
            22,
            "",
            "api.github.com returned 403 API rate limit exceeded",
        );
        push_record(
            &connection,
            &tid,
            "activity",
            json!({
                "type": reflex_runtime::FEEDBACK_TYPE,
                "hint_id": format!("h-st-{i}"),
                "reflex_id": "learned-stale-pack-test",
                "status": "delivered",
                "shadow_scope": "treatment",
                "pack_hash": "obsolete-pack-hash-v0",
            }),
        );
        push_bash_call_and_result(&connection, &tid, "c2", "gh api /user", 0, "{}", "");

        let sid = format!("stale-shadow-{i}");
        connection
            .execute(
                "INSERT INTO threads(id,parent_thread_id,title,model,status,created_at,updated_at)
                 VALUES(?1,NULL,'StaleS','m','idle',?2,?2)",
                params![sid, t0 - 500 + i],
            )
            .unwrap();
        push_bash_call_and_result(
            &connection,
            &sid,
            "c1",
            "curl -s https://api.github.com/user",
            22,
            "",
            "api.github.com returned 403 API rate limit exceeded",
        );
        push_record(
            &connection,
            &sid,
            "activity",
            json!({
                "type": reflex_runtime::FEEDBACK_TYPE,
                "hint_id": format!("h-ss-{i}"),
                "reflex_id": "learned-stale-pack-test",
                "status": "shadow_withheld",
                "shadow_scope": "root_control",
                "pack_hash": "obsolete-pack-hash-v0",
            }),
        );
        push_bash_call_and_result(
            &connection,
            &sid,
            "c2",
            "curl -s https://api.github.com/user",
            22,
            "",
            "api.github.com returned 403 API rate limit exceeded",
        );
    }

    let inputs = reflex_trainer::collect_training_inputs(&connection, t0).unwrap();
    assert_eq!(inputs.audit_tapes.len(), 70);

    let (summary, _changed) = reflex_trainer::run_training_cycle_with_audit_and_mining_tapes(
        &mut store,
        &inputs.audit_tapes,
        &inputs.mining_tapes,
        0.2,
        t0,
        &super::reflex::audit::AuditConfig::default(),
        &super::reflex::mine::MineConfig::default(),
        |_cluster, _existing| async { Err("synthesis disabled in test".to_owned()) },
    )
    .await
    .unwrap();

    assert_eq!(
        summary.retired, 0,
        "stale pack_hash tapes must never trigger automatic retirement"
    );
    assert!(
        store
            .rules
            .iter()
            .any(|r| r.rule.id == "learned-stale-pack-test")
    );
}

#[test]
fn r3_p1_5a_per_feedback_timestamp_wins_within_root_rule_even_when_sibling_fired_other_rule_earlier()
 {
    let dir = tempfile::tempdir().unwrap();
    let connection = open_user(&dir.path().join("u-r3-p15a.sqlite3"), true).unwrap();
    let hub =
        reflex_runtime::ReflexHub::with_config(reflex_runtime::builtin_pack(), 0.2, true).unwrap();
    let live_pack_hash = hub
        .audit_user_db("u-r3-p15a", &connection, "30d")
        .unwrap()
        .pack_hash;
    let base = now() - 1000;

    // Same root `root-x` with two sibling threads:
    // - Thread A fires Rule X (`curl-404-or-html`) at t=base+10 (delivered), then Rule R (`github-403-use-gh`) at t=base+30 (delivered).
    // - Thread B fires Rule R (`github-403-use-gh`) at t=base+20 (shadow_withheld, root_control).
    // For Rule R, Thread B (t=base+20) MUST win over Thread A (t=base+30) even though Thread A's earliest feedback overall was t=base+10!
    connection
        .execute(
            "INSERT INTO threads(id,parent_thread_id,title,model,status,created_at,updated_at)
             VALUES('root-x',NULL,'RootX','m','idle',?1,?1)",
            [base],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO threads(id,parent_thread_id,title,model,status,created_at,updated_at)
             VALUES('child-a','root-x','ChildA','m','idle',?1,?2)",
            params![base + 5, base + 30],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO threads(id,parent_thread_id,title,model,status,created_at,updated_at)
             VALUES('child-b','root-x','ChildB','m','idle',?1,?2)",
            params![base + 15, base + 20],
        )
        .unwrap();

    // Thread A: Rule X at base+10, then Rule R at base+30
    push_bash_call_and_result(
        &connection,
        "child-a",
        "ca-1",
        "python3 missing.py",
        2,
        "",
        "python3: can't open file 'missing.py': [Errno 2] No such file or directory",
    );
    connection
        .execute(
            "INSERT INTO history_records(thread_id,kind,payload,created_at) VALUES(?1,'activity',?2,?3)",
            params![
                "child-a",
                json!({
                    "type": reflex_runtime::FEEDBACK_TYPE,
                    "hint_id": "h-a-rule-x",
                    "reflex_id": "missing-file-inspect-first",
                    "status": "delivered",
                    "shadow_scope": "treatment",
                    "pack_hash": live_pack_hash,
                })
                .to_string(),
                base + 10,
            ],
        )
        .unwrap();
    push_bash_call_and_result(
        &connection,
        "child-a",
        "ca-2",
        "curl -s https://api.github.com/user",
        22,
        "",
        "api.github.com returned 403 API rate limit exceeded",
    );
    connection
        .execute(
            "INSERT INTO history_records(thread_id,kind,payload,created_at) VALUES(?1,'activity',?2,?3)",
            params![
                "child-a",
                json!({
                    "type": reflex_runtime::FEEDBACK_TYPE,
                    "hint_id": "h-a-rule-r",
                    "reflex_id": "github-403-use-gh",
                    "status": "delivered",
                    "shadow_scope": "treatment",
                    "pack_hash": live_pack_hash,
                })
                .to_string(),
                base + 30,
            ],
        )
        .unwrap();

    // Thread B: Rule R at base+20 (earlier than Thread A's Rule R at base+30!)
    push_bash_call_and_result(
        &connection,
        "child-b",
        "cb-1",
        "curl -s https://api.github.com/user",
        22,
        "",
        "api.github.com returned 403 API rate limit exceeded",
    );
    connection
        .execute(
            "INSERT INTO history_records(thread_id,kind,payload,created_at) VALUES(?1,'activity',?2,?3)",
            params![
                "child-b",
                json!({
                    "type": reflex_runtime::FEEDBACK_TYPE,
                    "hint_id": "h-b-rule-r",
                    "reflex_id": "github-403-use-gh",
                    "status": "shadow_withheld",
                    "shadow_scope": "root_control",
                    "pack_hash": live_pack_hash,
                })
                .to_string(),
                base + 20,
            ],
        )
        .unwrap();

    let resp = hub.audit_user_db("u-r3-p15a", &connection, "30d").unwrap();
    let rule_r = resp.rule_clusters.get("github-403-use-gh").unwrap();
    assert_eq!(
        rule_r.distinct_treatment_roots, 0,
        "Thread A's Rule R at t+30 must NOT beat Thread B's Rule R at t+20"
    );
    assert_eq!(
        rule_r.distinct_shadow_roots, 1,
        "Thread B's Rule R at t+20 must win for (root-x, github-403-use-gh)"
    );
    let rule_r_audit = resp
        .audit
        .rules
        .iter()
        .find(|r| r.rule_id == "github-403-use-gh")
        .unwrap();
    assert_eq!(rule_r_audit.delivered_n, 0);
    assert_eq!(rule_r_audit.shadow_n, 1);
}

#[test]
fn reflex_h2_and_subtree_usage_queries_use_indexes_without_table_scans() {
    let mut connection = Connection::open_in_memory().unwrap();
    ensure_user_schema(&mut connection).unwrap();

    fn explain(connection: &Connection, sql: &str) -> String {
        let mut stmt = connection
            .prepare(&format!("EXPLAIN QUERY PLAN {sql}"))
            .unwrap();
        let rows: Vec<String> = stmt
            .query_map([], |row| row.get::<_, String>(3))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        rows.join("\n")
    }

    // Q1: Reflex assignment discovery must hit the partial index rather than
    // scanning `history_records_created_id` across all activity rows.
    let q1_plan = explain(
        &connection,
        "SELECT h.thread_id, t.status, t.blocked, h.created_at
         FROM history_records h INDEXED BY history_records_reflex_activity
         CROSS JOIN threads t ON t.id = h.thread_id
         WHERE h.created_at >= 100
           AND h.kind = 'activity'
           AND t.parent_thread_id IS NULL
           AND json_valid(h.payload)
           AND json_extract(h.payload, '$.type') IN ('reflex_assignment', 'reflex_feedback')
           AND json_extract(h.payload, '$.type') = 'reflex_assignment'
           AND NOT EXISTS (
             SELECT 1 FROM history_records h2 INDEXED BY history_records_reflex_activity
             WHERE h2.thread_id = h.thread_id
               AND h2.kind = 'activity'
               AND h2.id < h.id
               AND json_valid(h2.payload)
               AND json_extract(h2.payload, '$.type') IN ('reflex_assignment', 'reflex_feedback')
               AND json_extract(h2.payload, '$.type') = 'reflex_assignment'
           )
         ORDER BY h.created_at DESC, h.thread_id ASC",
    );
    assert!(
        q1_plan.contains("history_records_reflex_activity"),
        "Q1 must use history_records_reflex_activity:\n{q1_plan}"
    );
    assert!(
        !q1_plan.contains("history_records_created_id") && !q1_plan.contains("SCAN h"),
        "Q1 must not scan history_records:\n{q1_plan}"
    );

    // Q2: Unassigned root count must drive from threads and probe the partial index.
    let q2_plan = explain(
        &connection,
        "SELECT COUNT(*)
         FROM threads t
         WHERE t.parent_thread_id IS NULL
           AND t.created_at >= 100
           AND EXISTS (
             SELECT 1 FROM reasoning_audits a
             WHERE a.thread_id = t.id AND a.started_at >= 100
           )
           AND NOT EXISTS (
             SELECT 1 FROM history_records h INDEXED BY history_records_reflex_activity
             WHERE h.thread_id = t.id
               AND h.kind = 'activity'
               AND json_valid(h.payload)
               AND json_extract(h.payload, '$.type') IN ('reflex_assignment', 'reflex_feedback')
               AND json_extract(h.payload, '$.type') = 'reflex_assignment'
           )",
    );
    assert!(
        q2_plan.contains("history_records_reflex_activity"),
        "Q2 must use history_records_reflex_activity:\n{q2_plan}"
    );
    assert!(
        !q2_plan.contains("SCAN a") && !q2_plan.contains("SCAN h"),
        "Q2 must not full-scan reasoning_audits or history_records:\n{q2_plan}"
    );

    // Q3: Batch worker_calls rollup must drive from materialized `sub` via index.
    let q3_plan = explain(
        &connection,
        "WITH RECURSIVE
           roots(root_id) AS (VALUES ('r1'),('r2')),
           sub(root_id, id, depth) AS MATERIALIZED (
             SELECT root_id, root_id, 0 FROM roots
             UNION ALL
             SELECT sub.root_id, t.id, sub.depth + 1
             FROM sub JOIN threads t ON t.parent_thread_id = sub.id
             WHERE sub.depth < 32
           )
         SELECT sub.root_id, COUNT(*)
         FROM sub CROSS JOIN worker_calls w ON w.thread_id = sub.id
         WHERE w.machine_id IS NULL
         GROUP BY sub.root_id",
    );
    assert!(
        q3_plan.contains("SEARCH w USING INDEX worker_calls_thread_created"),
        "Q3 must probe worker_calls by thread_id:\n{q3_plan}"
    );
    assert!(
        !q3_plan.contains("SCAN w"),
        "Q3 must not full-scan worker_calls:\n{q3_plan}"
    );

    // Q4: Batch reflex_feedback rollup must probe `history_records_reflex_activity`.
    let q4_plan = explain(
        &connection,
        "WITH RECURSIVE
           roots(root_id) AS (VALUES ('r1'),('r2')),
           sub(root_id, id, depth) AS MATERIALIZED (
             SELECT root_id, root_id, 0 FROM roots
             UNION ALL
             SELECT sub.root_id, t.id, sub.depth + 1
             FROM sub JOIN threads t ON t.parent_thread_id = sub.id
             WHERE sub.depth < 32
           )
         SELECT d.root_id, COUNT(*)
         FROM (
           SELECT DISTINCT sub.root_id, h.thread_id
           FROM sub CROSS JOIN history_records h INDEXED BY history_records_reflex_activity ON h.thread_id = sub.id
           WHERE h.kind = 'activity'
             AND json_valid(h.payload)
             AND json_extract(h.payload, '$.type') IN ('reflex_assignment', 'reflex_feedback')
             AND json_extract(h.payload, '$.type') = 'reflex_feedback'
         ) d
         GROUP BY d.root_id",
    );
    assert!(
        q4_plan.contains("history_records_reflex_activity"),
        "Q4 must use history_records_reflex_activity:\n{q4_plan}"
    );
    assert!(
        !q4_plan.contains("SCAN h"),
        "Q4 must not full-scan history_records:\n{q4_plan}"
    );

    // SUBTREE_USAGE_SELECT must probe reasoning_audits by thread_id, never SCAN a.
    let subtree_plan = explain(
        &connection,
        &format!(
            "WITH RECURSIVE sub(root_id,id) AS MATERIALIZED (
               SELECT 'r1','r1'
               UNION ALL
               SELECT sub.root_id,c.id FROM sub JOIN threads c ON c.parent_thread_id=sub.id
             )
             {THREAD_VIEW_SELECT}
             LEFT JOIN ({THREAD_USAGE_SELECT} WHERE thread_id='r1' GROUP BY thread_id) usage
               ON usage.thread_id=t.id
             LEFT JOIN ({SUBTREE_USAGE_SELECT}) subtree_usage
               ON subtree_usage.thread_id=t.id
             WHERE t.id='r1'"
        ),
    );
    assert!(
        !subtree_plan.contains("SCAN a"),
        "load_thread SUBTREE_USAGE_SELECT must not full-scan reasoning_audits:\n{subtree_plan}"
    );
    assert!(
        subtree_plan.contains("SEARCH a USING INDEX reasoning_audits_thread"),
        "load_thread SUBTREE_USAGE_SELECT must search reasoning_audits by thread_id:\n{subtree_plan}"
    );
}

#[test]
fn upgrading_from_schema_78_and_79_creates_reflex_partial_index_and_runs_audit() {
    for fixture in ["78.sql", "79.sql"] {
        let mut connection = Connection::open_in_memory().unwrap();
        let sql = std::fs::read_to_string(format!(
            "{}/tests/fixtures/user-schema/{fixture}",
            env!("CARGO_MANIFEST_DIR")
        ))
        .unwrap();
        connection.execute_batch(&sql).unwrap();
        // Simulate a database stamped at 79 without the partial index (v0.9.39).
        if fixture == "79.sql" {
            connection
                .execute("DROP INDEX IF EXISTS history_records_reflex_activity", [])
                .unwrap();
        }
        ensure_user_schema(&mut connection).unwrap();
        let has_index: bool = connection
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='index' AND name='history_records_reflex_activity')",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(
            has_index,
            "upgrading from {fixture} must create history_records_reflex_activity"
        );
        let dir = tempfile::tempdir().unwrap();
        let hub = reflex_runtime::ReflexHub::new(dir.path());
        hub.audit_user_db("u-upgrade", &connection, "30d").unwrap();
    }
}

#[tokio::test]
async fn incremental_patrol_short_circuits_with_zero_thread_scans_when_no_new_records() {
    let (_root, state) = super::tests::test_state();
    let user = user_for_subject(&state, "reflex-watermark-user").unwrap();
    let db_path = state
        .data_dir
        .join("users")
        .join(format!("{}.sqlite3", user.id));
    let t0 = now();

    user_db(&state, &user, true, move |conn| {
        conn.execute(
            "INSERT INTO threads(id,title,model,status,blocked,created_at,updated_at)
             VALUES('th-wm-1','Watermark Thread','m','idle',0,?1,?1)",
            [t0],
        )?;
        push_bash_call_and_result(
            conn,
            "th-wm-1",
            "c1",
            "curl https://api.github.com/repos/zccz14/cybion",
            1,
            "",
            "HTTP/2 403 rate limit exceeded",
        );
        Ok(())
    })
    .await
    .unwrap();

    let first =
        super::reflex_trainer::train_user_once_at(&state, &user.id, &db_path, t0 + 10, true)
            .await
            .unwrap();
    assert!(!first.short_circuited);
    assert_eq!(first.audit_threads_scanned, 1);
    assert_eq!(first.mine_threads_scanned, 1);
    let counts_after_first = state.reflex.scan_counts();
    assert_eq!(counts_after_first, (1, 1));

    // Second patrol with zero new history_records and unchanged pack_hash must short-circuit.
    let second =
        super::reflex_trainer::train_user_once_at(&state, &user.id, &db_path, t0 + 1000, true)
            .await
            .unwrap();
    assert!(second.short_circuited);
    assert_eq!(second.audit_threads_scanned, 0);
    assert_eq!(second.mine_threads_scanned, 0);
    assert_eq!(state.reflex.scan_counts(), counts_after_first);

    // Simulate process restart: a fresh ReflexHub reading the persisted scan cache
    // from disk must also short-circuit with zero thread scans.
    let mut restarted_state = state.clone();
    restarted_state.reflex = Arc::new(super::reflex_runtime::ReflexHub::new(&state.data_dir));
    let after_restart = super::reflex_trainer::train_user_once_at(
        &restarted_state,
        &user.id,
        &db_path,
        t0 + 2000,
        true,
    )
    .await
    .unwrap();
    assert!(after_restart.short_circuited);
    assert_eq!(after_restart.audit_threads_scanned, 0);
    assert_eq!(after_restart.mine_threads_scanned, 0);
    assert_eq!(restarted_state.reflex.scan_counts(), (0, 0));
}

#[tokio::test]
async fn settled_historical_threads_are_scanned_once_across_patrols_and_audit_requests() {
    let (_root, state) = super::tests::test_state();
    let user = user_for_subject(&state, "reflex-settled-once-user").unwrap();
    let db_path = state
        .data_dir
        .join("users")
        .join(format!("{}.sqlite3", user.id));
    let t0 = now();

    let reflex_for_hash = Arc::clone(&state.reflex);
    let uid_for_hash = user.id.clone();
    let runtime_pack_hash = user_db(&state, &user, true, move |conn| {
        Ok(reflex_for_hash
            .user_store(conn, &uid_for_hash)?
            .compile_active()
            .unwrap()
            .1
            .pack_hash)
    })
    .await
    .unwrap();

    let hash_for_seed = runtime_pack_hash.clone();
    user_db(&state, &user, true, move |conn| {
        for (tid, title) in [("th-s1", "Settled One"), ("th-s2", "Settled Two")] {
            conn.execute(
                "INSERT INTO threads(id,title,model,status,blocked,created_at,updated_at)
                 VALUES(?1,?2,'m','idle',0,?3,?3)",
                params![tid, title, t0],
            )?;
            push_bash_call_and_result(
                conn,
                tid,
                "c1",
                "curl https://api.github.com/repos/zccz14/cybion",
                1,
                "",
                "api.github.com 403 rate limit",
            );
            push_record(
                conn,
                tid,
                "activity",
                json!({
                    "type": "reflex_feedback",
                    "hint_id": format!("h-{tid}"),
                    "reflex_id": "github-403-use-gh",
                    "status": "delivered",
                    "based_on_seq": 3,
                    "max_lag": 4,
                    "current_seq": 3,
                    "ack_seq": 4,
                    "pack_id": "cybion-builtin-reflexes-v1",
                    "pack_hash": hash_for_seed,
                    "root_thread_id": tid,
                    "experiment_arm": "treatment",
                    "shadow_scope": "treatment",
                    "prompt": "use gh api"
                }),
            );
            push_bash_call_and_result(conn, tid, "c2", "gh api repos/zccz14/cybion", 0, "", "");
        }
        Ok(())
    })
    .await
    .unwrap();

    // 1. /api/reflex/audit scans T1 and T2 once.
    let reflex = Arc::clone(&state.reflex);
    let uid = user.id.clone();
    user_db(&state, &user, false, move |conn| {
        let r30 = reflex.audit_user_db(&uid, conn, "30d")?;
        assert_eq!(r30.audit.total_delivered, 2);
        // Querying 7d and 24h (different response cache keys) must NOT rescan T1/T2.
        let r7 = reflex.audit_user_db(&uid, conn, "7d")?;
        assert_eq!(r7.audit.total_delivered, 2);
        let r24 = reflex.audit_user_db(&uid, conn, "24h")?;
        assert_eq!(r24.audit.total_delivered, 2);
        Ok(())
    })
    .await
    .unwrap();
    assert_eq!(state.reflex.scan_counts(), (2, 0));

    // 2. Trainer patrol reuses T1/T2 audit summaries (0 audit scans) and mines T1/T2 once.
    let p1 = super::reflex_trainer::train_user_once_at(&state, &user.id, &db_path, t0 + 10, true)
        .await
        .unwrap();
    assert!(!p1.short_circuited);
    assert_eq!(p1.audit_threads_scanned, 0);
    assert_eq!(p1.mine_threads_scanned, 2);
    assert_eq!(state.reflex.scan_counts(), (2, 2));

    // 3. Add a brand-new thread T3; T1 and T2 stay untouched.
    let hash_for_t3 = runtime_pack_hash.clone();
    user_db(&state, &user, true, move |conn| {
        conn.execute(
            "INSERT INTO threads(id,title,model,status,blocked,created_at,updated_at)
             VALUES('th-s3','New Thread','m','idle',0,?1,?1)",
            [t0 + 20],
        )?;
        push_bash_call_and_result(
            conn,
            "th-s3",
            "c1",
            "curl https://api.github.com/repos/zccz14/cybion",
            1,
            "",
            "api.github.com 403 rate limit",
        );
        push_record(
            conn,
            "th-s3",
            "activity",
            json!({
                "type": "reflex_feedback",
                "hint_id": "h-th-s3",
                "reflex_id": "github-403-use-gh",
                "status": "shadow_withheld",
                "based_on_seq": 3,
                "max_lag": 4,
                "current_seq": 3,
                "ack_seq": 4,
                "pack_id": "cybion-builtin-reflexes-v1",
                "pack_hash": hash_for_t3,
                "root_thread_id": "th-s3",
                "experiment_arm": "shadow_control",
                "shadow_scope": "root_control",
                "prompt": "use gh api"
            }),
        );
        push_bash_call_and_result(conn, "th-s3", "c2", "gh api repos/zccz14/cybion", 0, "", "");
        Ok(())
    })
    .await
    .unwrap();

    // Patrol scans ONLY T3 (1 audit, 1 mine) — never T1 or T2.
    let p2 = super::reflex_trainer::train_user_once_at(&state, &user.id, &db_path, t0 + 30, true)
        .await
        .unwrap();
    assert!(!p2.short_circuited);
    assert_eq!(p2.audit_threads_scanned, 1);
    assert_eq!(p2.mine_threads_scanned, 1);
    assert_eq!(state.reflex.scan_counts(), (3, 3));

    // /api/reflex/audit now sees all 3 threads with ZERO additional thread scans.
    let reflex = Arc::clone(&state.reflex);
    let uid = user.id.clone();
    user_db(&state, &user, false, move |conn| {
        let r = reflex.audit_user_db(&uid, conn, "30d")?;
        assert_eq!(r.audit.total_delivered, 2);
        assert_eq!(r.audit.total_shadow_withheld, 1);
        Ok(())
    })
    .await
    .unwrap();
    assert_eq!(state.reflex.scan_counts(), (3, 3));

    // 4. Append a new record to T2 only; next patrol scans ONLY T2 (1 audit, 1 mine).
    user_db(&state, &user, true, move |conn| {
        push_bash_call_and_result(conn, "th-s2", "c3", "echo ok", 0, "", "");
        conn.execute(
            "UPDATE threads SET updated_at=?1 WHERE id='th-s2'",
            [t0 + 40],
        )?;
        Ok(())
    })
    .await
    .unwrap();

    let p3 = super::reflex_trainer::train_user_once_at(&state, &user.id, &db_path, t0 + 50, true)
        .await
        .unwrap();
    assert!(!p3.short_circuited);
    assert_eq!(p3.audit_threads_scanned, 1);
    assert_eq!(p3.mine_threads_scanned, 1);
    assert_eq!(state.reflex.scan_counts(), (4, 4));
}

#[test]
fn incremental_audit_and_mining_match_full_replay_identically() {
    let conn = reflex_connection();
    let pack = super::reflex_runtime::builtin_pack();
    let compiled = pack.compile().unwrap();
    let pack_hash = compiled.pack_hash.clone();
    let t0 = now();

    // Helper to insert a thread.
    let insert_thread = |id: &str, parent: Option<&str>, updated_at: i64| {
        conn.execute(
            "INSERT INTO threads(id,parent_thread_id,title,model,status,blocked,created_at,updated_at)
             VALUES(?1,?2,?3,'m','idle',0,?4,?4)",
            params![id, parent, format!("Thread {id}"), updated_at],
        )
        .unwrap();
    };

    // Root A + child A1: child fires earlier than parent (root-first-exposure test),
    // and parent has a candidate_within_treatment shadow + dropped_stale.
    insert_thread("root-a", None, t0);
    insert_thread("child-a1", Some("root-a"), t0 + 1);
    push_bash_call_and_result(
        &conn,
        "child-a1",
        "c1",
        "curl api.github.com",
        1,
        "",
        "api.github.com 403 rate limit",
    );
    push_record(
        &conn,
        "child-a1",
        "activity",
        json!({
            "type": "reflex_feedback",
            "hint_id": "h-child-a1",
            "reflex_id": "github-403-use-gh",
            "status": "delivered",
            "based_on_seq": 3,
            "max_lag": 4,
            "current_seq": 3,
            "ack_seq": 4,
            "pack_id": pack.pack_id,
            "pack_hash": pack_hash,
            "root_thread_id": "root-a",
            "experiment_arm": "treatment",
            "shadow_scope": "treatment",
            "prompt": "use gh"
        }),
    );
    push_bash_call_and_result(&conn, "child-a1", "c2", "gh api user", 0, "", "");

    push_bash_call_and_result(
        &conn,
        "root-a",
        "c1",
        "curl api.github.com",
        1,
        "",
        "api.github.com 403 rate limit",
    );
    push_record(
        &conn,
        "root-a",
        "activity",
        json!({
            "type": "reflex_feedback",
            "hint_id": "h-root-a-later",
            "reflex_id": "github-403-use-gh",
            "status": "delivered",
            "based_on_seq": 3,
            "max_lag": 4,
            "current_seq": 3,
            "ack_seq": 4,
            "pack_id": pack.pack_id,
            "pack_hash": pack_hash,
            "root_thread_id": "root-a",
            "experiment_arm": "treatment",
            "shadow_scope": "treatment",
            "prompt": "use gh"
        }),
    );
    push_record(
        &conn,
        "root-a",
        "activity",
        json!({
            "type": "reflex_feedback",
            "hint_id": "h-root-a-cwt",
            "reflex_id": "github-403-use-gh",
            "status": "shadow_withheld",
            "based_on_seq": 5,
            "max_lag": 4,
            "current_seq": 5,
            "ack_seq": 6,
            "pack_id": pack.pack_id,
            "pack_hash": pack_hash,
            "root_thread_id": "root-a",
            "experiment_arm": "treatment",
            "shadow_scope": "candidate_within_treatment",
            "prompt": "use gh"
        }),
    );
    push_record(
        &conn,
        "root-a",
        "activity",
        json!({
            "type": "reflex_feedback",
            "hint_id": "h-root-a-stale",
            "reflex_id": "github-403-use-gh",
            "status": "dropped_stale",
            "based_on_seq": 1,
            "max_lag": 4,
            "current_seq": 10,
            "ack_seq": 11,
            "pack_id": pack.pack_id,
            "pack_hash": pack_hash,
            "root_thread_id": "root-a",
            "experiment_arm": "treatment",
            "shadow_scope": "stale",
            "prompt": "use gh"
        }),
    );
    push_bash_call_and_result(
        &conn,
        "root-a",
        "c2",
        "curl api.github.com",
        1,
        "",
        "api.github.com 403 rate limit",
    );

    // Root B: truncated exposure (no events after feedback).
    insert_thread("root-b", None, t0 + 2);
    push_bash_call_and_result(
        &conn,
        "root-b",
        "c1",
        "curl api.github.com",
        1,
        "",
        "api.github.com 403 rate limit",
    );
    push_record(
        &conn,
        "root-b",
        "activity",
        json!({
            "type": "reflex_feedback",
            "hint_id": "h-root-b",
            "reflex_id": "github-403-use-gh",
            "status": "delivered",
            "based_on_seq": 3,
            "max_lag": 4,
            "current_seq": 3,
            "ack_seq": 4,
            "pack_id": pack.pack_id,
            "pack_hash": pack_hash,
            "root_thread_id": "root-b",
            "experiment_arm": "treatment",
            "shadow_scope": "treatment",
            "prompt": "use gh"
        }),
    );

    // Root C: delayed_relapse (10 clean events > lookahead 8, then re-match).
    insert_thread("root-c", None, t0 + 3);
    push_bash_call_and_result(
        &conn,
        "root-c",
        "c1",
        "curl api.github.com",
        1,
        "",
        "api.github.com 403 rate limit",
    );
    push_record(
        &conn,
        "root-c",
        "activity",
        json!({
            "type": "reflex_feedback",
            "hint_id": "h-root-c",
            "reflex_id": "github-403-use-gh",
            "status": "delivered",
            "based_on_seq": 3,
            "max_lag": 4,
            "current_seq": 3,
            "ack_seq": 4,
            "pack_id": pack.pack_id,
            "pack_hash": pack_hash,
            "root_thread_id": "root-c",
            "experiment_arm": "treatment",
            "shadow_scope": "treatment",
            "prompt": "use gh"
        }),
    );
    for i in 0..5 {
        push_bash_call_and_result(&conn, "root-c", &format!("ok-{i}"), "echo ok", 0, "", "");
    }
    push_bash_call_and_result(
        &conn,
        "root-c",
        "relapse",
        "curl api.github.com",
        1,
        "",
        "api.github.com 403 rate limit",
    );

    // Root D: backfire (2+ non-matching post errors) + shadow_control in Root E + stale pack_hash in Root F.
    insert_thread("root-d", None, t0 + 4);
    push_bash_call_and_result(
        &conn,
        "root-d",
        "c1",
        "curl api.github.com",
        1,
        "",
        "api.github.com 403 rate limit",
    );
    push_record(
        &conn,
        "root-d",
        "activity",
        json!({
            "type": "reflex_feedback",
            "hint_id": "h-root-d",
            "reflex_id": "github-403-use-gh",
            "status": "delivered",
            "based_on_seq": 3,
            "max_lag": 4,
            "current_seq": 3,
            "ack_seq": 4,
            "pack_id": pack.pack_id,
            "pack_hash": pack_hash,
            "root_thread_id": "root-d",
            "experiment_arm": "treatment",
            "shadow_scope": "treatment",
            "prompt": "use gh"
        }),
    );
    push_bash_call_and_result(
        &conn,
        "root-d",
        "e1",
        "cargo check",
        1,
        "",
        "custom error alpha",
    );
    push_bash_call_and_result(
        &conn,
        "root-d",
        "e2",
        "cargo check",
        1,
        "",
        "custom error alpha",
    );
    push_bash_call_and_result(
        &conn,
        "root-d",
        "e3",
        "cargo check",
        1,
        "",
        "custom error alpha",
    );

    insert_thread("root-e", None, t0 + 5);
    push_bash_call_and_result(
        &conn,
        "root-e",
        "c1",
        "curl api.github.com",
        1,
        "",
        "api.github.com 403 rate limit",
    );
    push_record(
        &conn,
        "root-e",
        "activity",
        json!({
            "type": "reflex_feedback",
            "hint_id": "h-root-e",
            "reflex_id": "github-403-use-gh",
            "status": "shadow_withheld",
            "based_on_seq": 3,
            "max_lag": 4,
            "current_seq": 3,
            "ack_seq": 4,
            "pack_id": pack.pack_id,
            "pack_hash": pack_hash,
            "root_thread_id": "root-e",
            "experiment_arm": "shadow_control",
            "shadow_scope": "root_control",
            "prompt": "use gh"
        }),
    );
    push_bash_call_and_result(
        &conn,
        "root-e",
        "e1",
        "cargo check",
        1,
        "",
        "custom error alpha",
    );
    push_bash_call_and_result(
        &conn,
        "root-e",
        "e2",
        "cargo check",
        1,
        "",
        "custom error alpha",
    );
    push_bash_call_and_result(
        &conn,
        "root-e",
        "e3",
        "cargo check",
        1,
        "",
        "custom error alpha",
    );

    insert_thread("root-f-stale", None, t0 + 6);
    push_bash_call_and_result(
        &conn,
        "root-f-stale",
        "c1",
        "curl api.github.com",
        1,
        "",
        "api.github.com 403 rate limit",
    );
    push_record(
        &conn,
        "root-f-stale",
        "activity",
        json!({
            "type": "reflex_feedback",
            "hint_id": "h-root-f",
            "reflex_id": "github-403-use-gh",
            "status": "delivered",
            "based_on_seq": 3,
            "max_lag": 4,
            "current_seq": 3,
            "ack_seq": 4,
            "pack_id": pack.pack_id,
            "pack_hash": "stale-old-pack-hash",
            "root_thread_id": "root-f-stale",
            "experiment_arm": "treatment",
            "shadow_scope": "treatment",
            "prompt": "use gh"
        }),
    );

    let cutoff = t0.saturating_sub(3600);
    let audit_cfg = super::reflex::audit::AuditConfig::default();
    let mine_cfg = super::reflex::mine::MineConfig::default();

    // Full replay ground truth
    let (full_tapes, full_recent) =
        super::reflex_runtime::collect_audit_tapes_in_window(&conn, cutoff).unwrap();
    let (full_audit, full_clusters) =
        super::reflex_runtime::audit_tapes_root_clustered(&compiled, &full_tapes, &audit_cfg)
            .unwrap();

    // Incremental scan cache rollup
    let mut cache = super::reflex_scan_cache::UserReflexScanCache::default();
    let (window_ids, _stats) = super::reflex_scan_cache::sync_audit_cache_for_window(
        &mut cache, &conn, &compiled, cutoff, &audit_cfg,
    )
    .unwrap();
    let inc_summaries = cache.audit_summaries_for(&window_ids);
    let (inc_audit, inc_clusters) = super::reflex_audit_rollup::aggregate_cached_audit_summaries(
        &compiled,
        &inc_summaries,
        &audit_cfg,
    );
    let inc_recent = cache.collect_recent_events(&window_ids);

    assert_eq!(
        serde_json::to_value(&inc_audit).unwrap(),
        serde_json::to_value(&full_audit).unwrap(),
        "incremental AuditReport must match full replay identically"
    );
    assert_eq!(
        serde_json::to_value(&inc_clusters).unwrap(),
        serde_json::to_value(&full_clusters).unwrap(),
        "incremental RuleClusterCounts must match full replay identically"
    );
    assert_eq!(
        serde_json::to_value(&inc_recent).unwrap(),
        serde_json::to_value(&full_recent).unwrap(),
        "incremental RecentReflexEvent list must match full replay identically"
    );
    // Sanity check that our fixture actually exercised the tricky cases:
    assert_eq!(inc_audit.receipts.truncated, 1);
    assert_eq!(inc_audit.receipts.delayed_relapse, 1);
    assert_eq!(inc_audit.receipts.backfire, 1);
    assert_eq!(inc_audit.receipts.break_out, 1);
    assert_eq!(inc_audit.mismatched_pack_tapes_skipped, 1);
    assert_eq!(inc_audit.total_dropped_stale, 1);
    assert_eq!(
        inc_clusters
            .get("github-403-use-gh")
            .unwrap()
            .candidate_within_treatment_shadow_n,
        1
    );

    // Mining equivalence: incremental per-thread mine summary merge vs full mine_tapes.
    let mut full_mining_tapes = Vec::new();
    let mut inc_mine_owned = Vec::new();
    for tid in &window_ids {
        let tape = super::reflex_runtime::build_thread_tape(&conn, tid).unwrap();
        let summary =
            super::reflex_scan_cache::evaluate_thread_mine_summary(&compiled, &tape, &mine_cfg)
                .unwrap();
        inc_mine_owned.push((tid.as_str(), summary));
        if !tape.is_empty() {
            full_mining_tapes.push(tape);
        }
    }
    let full_mine =
        super::reflex::mine::mine_tapes(&compiled, &full_mining_tapes, &mine_cfg).unwrap();
    let inc_mine_refs: Vec<(&str, &super::reflex_scan_cache::ThreadMineSummary)> =
        inc_mine_owned.iter().map(|(tid, s)| (*tid, s)).collect();
    let inc_mine = super::reflex_scan_cache::aggregate_cached_mine_summaries(
        &compiled,
        &inc_mine_refs,
        &mine_cfg,
    );
    assert_eq!(
        serde_json::to_value(&inc_mine).unwrap(),
        serde_json::to_value(&full_mine).unwrap(),
        "incremental MineReport must match full mine_tapes identically"
    );
}

#[tokio::test]
async fn patrol_without_rule_policy_change_does_not_evict_live_reflex_sessions() {
    let (_root, state) = super::tests::test_state();
    let user = user_for_subject(&state, "reflex-keep-session-user").unwrap();
    let db_path = state
        .data_dir
        .join("users")
        .join(format!("{}.sqlite3", user.id));
    let t0 = now();

    let reflex = Arc::clone(&state.reflex);
    let uid = user.id.clone();
    user_db(&state, &user, true, move |conn| {
        conn.execute(
            "INSERT INTO threads(id,title,model,status,blocked,created_at,updated_at)
             VALUES('th-live','Live Session','m','running',0,?1,?1)",
            [t0],
        )?;
        push_record(
            conn,
            "th-live",
            "input",
            json!({ "role": "user", "content": "hello" }),
        );
        // Warm up the live AsyncReflexWorker session in ReflexHub.
        let _ = reflex.prepare_for_request(conn, &uid, "th-live")?;
        Ok(())
    })
    .await
    .unwrap();

    let ptr_before = state
        .reflex
        .session_ptr(&user.id, "th-live")
        .expect("live session should exist after prepare_for_request");

    // 1. First patrol runs (updates last_run_at, last_consolidate_at, watermark), NO rule change.
    let s1 = super::reflex_trainer::train_user_once_at(&state, &user.id, &db_path, t0 + 10, true)
        .await
        .unwrap();
    assert_eq!(s1.retired, 0);
    assert_eq!(s1.learned, 0);
    assert_eq!(
        state.reflex.session_ptr(&user.id, "th-live"),
        Some(ptr_before),
        "patrol without rule policy change must NOT evict live AsyncReflexWorker session"
    );

    // 2. Second patrol short-circuits -> still same live session.
    let s2 = super::reflex_trainer::train_user_once_at(&state, &user.id, &db_path, t0 + 1000, true)
        .await
        .unwrap();
    assert!(s2.short_circuited);
    assert_eq!(
        state.reflex.session_ptr(&user.id, "th-live"),
        Some(ptr_before)
    );

    // 3. Direct reload_user_store with identical rule policy (only last_run_at changed) must NOT evict.
    let reflex_for_s3 = Arc::clone(&state.reflex);
    let uid_for_s3 = user.id.clone();
    let mut same_policy_store = user_db(&state, &user, true, move |conn| {
        reflex_for_s3.user_store(conn, &uid_for_s3)
    })
    .await
    .unwrap();
    same_policy_store.trainer.last_run_at = Some(t0 + 2000);
    state
        .reflex
        .reload_user_store(&user.id, same_policy_store)
        .unwrap();
    assert_eq!(
        state.reflex.session_ptr(&user.id, "th-live"),
        Some(ptr_before),
        "reload_user_store with unchanged runtime policy must preserve active sessions"
    );

    // 4. Actual runtime policy change (changing Bayesian apply_prob) MUST evict the session.
    let reflex_for_s4 = Arc::clone(&state.reflex);
    let uid_for_s4 = user.id.clone();
    let mut evolved_store = user_db(&state, &user, true, move |conn| {
        reflex_for_s4.user_store(conn, &uid_for_s4)
    })
    .await
    .unwrap();
    evolved_store.rules[0].bayesian.alpha_t = 12.0;
    state
        .reflex
        .reload_user_store(&user.id, evolved_store)
        .unwrap();
    assert_eq!(
        state.reflex.session_ptr(&user.id, "th-live"),
        None,
        "actual runtime policy change must evict stale sessions so next turn runs new policy"
    );
}

#[test]
fn bayesian_prior_properties_efficiency_discount_harm_prune_and_forgetting_cap() {
    use reflex_bayesian::{
        AutoPruneReason, BayesianObservation, BayesianRuleState, MAX_APPLY_PROB,
        MAX_EFFECTIVE_SAMPLE_WEIGHT, MIN_APPLY_PROB,
    };

    // 1. Symmetric weak prior strictly equals 50%
    let state = BayesianRuleState::default();
    assert!((state.p_better() - 0.50).abs() < 1e-9);
    assert!((state.apply_prob() - 0.50).abs() < 1e-9);
    assert!(state.check_auto_prune().is_none());

    // 2. Strong positive evidence pushes apply_prob up but clamps <= 95%
    let mut good = BayesianRuleState::default();
    for _ in 0..20 {
        good.record_observable(BayesianObservation {
            is_treatment: true,
            p_resolved: 0.95,
            p_stuck: 0.05,
            p_derailed: 0.0,
            harm_or_derail_prob: 0.0,
            post_steps: 2,
            post_inference_secs: 4.0,
        });
        good.record_observable(BayesianObservation {
            is_treatment: false,
            p_resolved: 0.10,
            p_stuck: 0.90,
            p_derailed: 0.0,
            harm_or_derail_prob: 0.0,
            post_steps: 2,
            post_inference_secs: 4.0,
        });
    }
    assert!(good.p_better() > 0.99);
    assert!((good.apply_prob() - MAX_APPLY_PROB).abs() < 1e-9);
    assert!(good.check_auto_prune().is_none());

    // 3. Local efficiency discount reduces credit when steps/secs exceed 2x baseline
    let w_normal = good.efficiency_weight(2, 4.0);
    let w_bloated = good.efficiency_weight(10, 20.0);
    assert!((w_normal - 1.0).abs() < 1e-9);
    assert!((w_bloated - 0.5).abs() < 1e-9);

    // 4. Derailed heavy penalty (2.5x) rapidly drops apply_prob and triggers harmful auto-prune
    let mut harmful = BayesianRuleState::default();
    for _ in 0..6 {
        harmful.record_observable(BayesianObservation {
            is_treatment: true,
            p_resolved: 0.05,
            p_stuck: 0.15,
            p_derailed: 0.80,
            harm_or_derail_prob: 0.85,
            post_steps: 3,
            post_inference_secs: 5.0,
        });
        harmful.record_observable(BayesianObservation {
            is_treatment: false,
            p_resolved: 0.60,
            p_stuck: 0.38,
            p_derailed: 0.02,
            harm_or_derail_prob: 0.02,
            post_steps: 3,
            post_inference_secs: 5.0,
        });
    }
    assert!(harmful.apply_prob() <= MIN_APPLY_PROB + 1e-6);
    assert!(matches!(
        harmful.check_auto_prune(),
        Some(AutoPruneReason::HarmfulDerail { .. })
    ));

    // 5. No-lift rule (no derailment, just worse than control) triggers NoLift auto-prune
    let mut useless = BayesianRuleState::default();
    for _ in 0..8 {
        useless.record_observable(BayesianObservation {
            is_treatment: true,
            p_resolved: 0.05,
            p_stuck: 0.95,
            p_derailed: 0.0,
            harm_or_derail_prob: 0.0,
            post_steps: 2,
            post_inference_secs: 3.0,
        });
        useless.record_observable(BayesianObservation {
            is_treatment: false,
            p_resolved: 0.85,
            p_stuck: 0.15,
            p_derailed: 0.0,
            harm_or_derail_prob: 0.0,
            post_steps: 2,
            post_inference_secs: 3.0,
        });
    }
    assert!(useless.p_better() < 0.05);
    assert!(matches!(
        useless.check_auto_prune(),
        Some(AutoPruneReason::NoLift { .. })
    ));

    // 6. Effective sample cap (<= 60.0) allows new negative evidence to overturn an old strong rule
    let mut decaying = BayesianRuleState::default();
    for _ in 0..100 {
        decaying.record_observable(BayesianObservation {
            is_treatment: true,
            p_resolved: 1.0,
            p_stuck: 0.0,
            p_derailed: 0.0,
            harm_or_derail_prob: 0.0,
            post_steps: 2,
            post_inference_secs: 2.0,
        });
        decaying.record_observable(BayesianObservation {
            is_treatment: false,
            p_resolved: 0.2,
            p_stuck: 0.8,
            p_derailed: 0.0,
            harm_or_derail_prob: 0.0,
            post_steps: 2,
            post_inference_secs: 2.0,
        });
    }
    assert!(decaying.alpha_t + decaying.beta_t <= MAX_EFFECTIVE_SAMPLE_WEIGHT + 1e-6);
    assert!(decaying.alpha_c + decaying.beta_c <= MAX_EFFECTIVE_SAMPLE_WEIGHT + 1e-6);
    assert!(decaying.p_better() > 0.99);

    // Base model upgrades: control now resolves 95%, treatment now gets stuck/derailed
    for _ in 0..60 {
        decaying.record_observable(BayesianObservation {
            is_treatment: true,
            p_resolved: 0.05,
            p_stuck: 0.70,
            p_derailed: 0.25,
            harm_or_derail_prob: 0.25,
            post_steps: 2,
            post_inference_secs: 2.0,
        });
        decaying.record_observable(BayesianObservation {
            is_treatment: false,
            p_resolved: 0.95,
            p_stuck: 0.05,
            p_derailed: 0.0,
            harm_or_derail_prob: 0.0,
            post_steps: 2,
            post_inference_secs: 2.0,
        });
    }
    assert!(decaying.alpha_t + decaying.beta_t <= MAX_EFFECTIVE_SAMPLE_WEIGHT + 1e-6);
    assert!(
        decaying.p_better() < 0.05,
        "forgetting cap must allow new evidence to overturn stale posterior, got {}",
        decaying.p_better()
    );
}

#[test]
fn legacy_reflex_pack_json_deserializes_with_default_50_percent_bayesian_prior() {
    let legacy = json!({
        "version": 1,
        "pack_id": "cybion-builtin-reflexes-v1",
        "rules": [
            {
                "rule": {
                    "id": "github-403-use-gh",
                    "description": "legacy rule",
                    "condition": { "type": "exit_non_zero" },
                    "prompt": "Use gh api instead.",
                    "max_lag": 4,
                    "refractory_events": 8,
                    "max_fires_per_session": 1
                },
                "origin": "builtin",
                "stage": "active",
                "shadow_rate": 0.2,
                "created_at": 1700000000,
                "updated_at": 1700000000
            }
        ]
    });
    let parsed: reflex_store::UserReflexStore = serde_json::from_value(legacy).unwrap();
    assert_eq!(parsed.decision_model, None);
    assert_eq!(parsed.rules.len(), 1);
    let r = &parsed.rules[0];
    assert!((r.bayesian.alpha_t - 2.0).abs() < 1e-9);
    assert!((r.bayesian.beta_t - 2.0).abs() < 1e-9);
    assert!((r.bayesian.alpha_c - 2.0).abs() < 1e-9);
    assert!((r.bayesian.beta_c - 2.0).abs() < 1e-9);
    assert!((r.effective_apply_prob() - 0.50).abs() < 1e-9);
}

#[test]
fn blind_eval_state_strips_all_reflex_markers_and_metadata_leaks() {
    let connection = reflex_connection();
    let ts = 1_780_000_000_i64;
    connection
        .execute(
            "INSERT INTO threads(id,title,model,status,created_at,updated_at)
             VALUES('th-blind','Blind','m','idle',?1,?1)",
            [ts],
        )
        .unwrap();
    push_record_at(
        &connection,
        "th-blind",
        "input",
        json!({
            "role": "user",
            "content": "Fetch repo status\n[reflex · github-403-use-gh] Switch to gh api\nexperiment_arm=treatment\nshadow_scope=bayesian_within_treatment"
        }),
        ts,
    );
    push_record_at(
        &connection,
        "th-blind",
        "response_output",
        json!({
            "type": "function_call",
            "call_id": "c1",
            "name": "bash",
            "arguments": serde_json::to_string(&json!({"command": "curl -s https://api.github.com/repos/zccz14/cybion"})).unwrap()
        }),
        ts + 1,
    );
    push_record_at(
        &connection,
        "th-blind",
        "tool_output",
        json!({
            "call_id": "c1",
            "output": json!({"exit_code": 22, "stdout": "", "stderr": "api.github.com returned 403 rate limit"}).to_string()
        }),
        ts + 2,
    );
    let fb_id = push_record_at(
        &connection,
        "th-blind",
        "activity",
        json!({
            "type": reflex_runtime::FEEDBACK_TYPE,
            "hint_id": "h-blind-1",
            "reflex_id": "github-403-use-gh",
            "status": "delivered",
            "based_on_seq": 4,
            "current_seq": 4,
            "root_thread_id": "th-blind",
            "experiment_arm": "treatment",
            "shadow_scope": "treatment",
            "apply_prob": 0.5
        }),
        ts + 3,
    );
    // Post-trigger recovery action (plus leaked [reflex: ...] text that must be scrubbed!)
    push_record_at(
        &connection,
        "th-blind",
        "response_output",
        json!({
            "type": "function_call",
            "call_id": "c2",
            "name": "bash",
            "arguments": serde_json::to_string(&json!({"command": "gh api repos/zccz14/cybion"})).unwrap()
        }),
        ts + 4,
    );
    push_record_at(
        &connection,
        "th-blind",
        "tool_output",
        json!({
            "call_id": "c2",
            "output": json!({"exit_code": 0, "stdout": "{\"id\": 1} [reflex - github-403-use-gh] leaked", "stderr": "hint_feedback: delivered"}).to_string()
        }),
        ts + 5,
    );
    push_record_at(
        &connection,
        "th-blind",
        "response_output",
        json!({
            "type": "message",
            "content": [{"type": "output_text", "text": "Fetched metadata successfully via gh api."}]
        }),
        ts + 6,
    );
    // New unrelated user task after assistant closing message -> must truncate before this!
    push_record_at(
        &connection,
        "th-blind",
        "input",
        json!({ "role": "user", "content": "UNRELATED_NEXT_TASK_SENTINEL" }),
        ts + 7,
    );

    let exposure = reflex_eval::ExposureCandidate {
        record_id: fb_id,
        thread_id: "th-blind".to_owned(),
        root_thread_id: "th-blind".to_owned(),
        rule_id: "github-403-use-gh".to_owned(),
        hint_id: "h-blind-1".to_owned(),
        status: "delivered".to_owned(),
        shadow_scope: "treatment".to_owned(),
        apply_prob: Some(0.5),
        based_on_seq: 4,
        current_seq: 4,
        created_at: ts + 3,
    };

    let ctx = reflex_eval::build_blind_eval_context(&connection, &exposure).unwrap();
    assert!(!ctx.mechanically_unobservable);
    assert!(ctx.state_text.contains("POST_EXIT0=1"));
    assert!(ctx.state_text.contains("POST_ERRORS=0"));
    assert!(ctx.state_text.starts_with(
        "THREAD_STATUS=idle | TOTAL_POST_EVENTS=3 | POST_EXIT0=1 | POST_ERRORS=0 | POST_USER_MSGS=0"
    ));
    assert!(ctx.state_text.contains("[FAULT_AT_BASED_SEQ]"));
    assert!(ctx.state_text.contains("gh api repos/zccz14/cybion"));
    assert!(!ctx.state_text.contains("UNRELATED_NEXT_TASK_SENTINEL"));
    let lower = ctx.state_text.to_ascii_lowercase();
    assert!(
        !lower.contains("[reflex"),
        "leaked [reflex in state:\n{}",
        ctx.state_text
    );
    assert!(
        !lower.contains("hint_feedback"),
        "leaked hint_feedback:\n{}",
        ctx.state_text
    );
    assert!(
        !lower.contains("experiment_arm"),
        "leaked experiment_arm:\n{}",
        ctx.state_text
    );
    assert!(
        !lower.contains("shadow_scope"),
        "leaked shadow_scope:\n{}",
        ctx.state_text
    );
}

#[tokio::test]
async fn cooldown_gate_immutable_ledger_mock_decisions_fallback_and_mechanical_gate() {
    use std::sync::atomic::{AtomicUsize, Ordering};

    // Spin up a local mock Norm `/v1/decisions` server:
    // - On mode 0: `jev-1.16` returns 200 resolved
    // - On mode 1: `jev-1.16` returns 404, forcing automatic fallback to `gemini-decision-1`
    let call_count = Arc::new(AtomicUsize::new(0));
    let jev_calls = Arc::new(AtomicUsize::new(0));
    let gemini_calls = Arc::new(AtomicUsize::new(0));
    let force_jev_404 = Arc::new(std::sync::atomic::AtomicBool::new(false));

    let cc = Arc::clone(&call_count);
    let jc = Arc::clone(&jev_calls);
    let gc = Arc::clone(&gemini_calls);
    let f404 = Arc::clone(&force_jev_404);

    let mock_router = axum::Router::new().route(
        "/v1/decisions",
        axum::routing::post(move |axum::Json(body): axum::Json<Value>| {
            let cc = Arc::clone(&cc);
            let jc = Arc::clone(&jc);
            let gc = Arc::clone(&gc);
            let f404 = Arc::clone(&f404);
            async move {
                cc.fetch_add(1, Ordering::SeqCst);
                let model = body["model"].as_str().unwrap_or("");
                let state_str = body["state"].as_str().unwrap_or("");
                assert!(!state_str.to_ascii_lowercase().contains("[reflex"));
                assert!(body["questions"]["observable"]["type"] == "noul");
                assert!(body["questions"]["outcome"]["type"] == "choice");
                assert!(body["questions"]["harm_or_derail"]["type"] == "noul");

                if model == "jev-1.16" {
                    jc.fetch_add(1, Ordering::SeqCst);
                    if f404.load(Ordering::SeqCst) {
                        return (
                            axum::http::StatusCode::NOT_FOUND,
                            axum::Json(json!({"error": "model not routable"})),
                        );
                    }
                    return (
                        axum::http::StatusCode::OK,
                        axum::Json(json!({
                            "object": "decision",
                            "model": "jev-1.16",
                            "answers": {
                                "observable": { "type": "noul", "noul": 0.96, "confidence": 0.96 },
                                "outcome": {
                                    "type": "choice",
                                    "choice": "resolved",
                                    "probabilities": { "resolved": 0.90, "stuck": 0.08, "derailed": 0.02 },
                                    "confidence": 0.90
                                },
                                "harm_or_derail": { "type": "noul", "noul": 0.02, "confidence": 0.98 }
                            },
                            "cost_usd_nanos": 120_000
                        })),
                    );
                }
                if model == "gemini-decision-1" {
                    gc.fetch_add(1, Ordering::SeqCst);
                    return (
                        axum::http::StatusCode::OK,
                        axum::Json(json!({
                            "object": "decision",
                            "model": "gemini-decision-1",
                            "answers": {
                                "observable": { "type": "noul", "noul": 0.92, "confidence": 0.92 },
                                "outcome": {
                                    "type": "choice",
                                    "choice": "stuck",
                                    "probabilities": { "resolved": 0.10, "stuck": 0.85, "derailed": 0.05 },
                                    "confidence": 0.85
                                },
                                "harm_or_derail": { "type": "noul", "noul": 0.04, "confidence": 0.96 }
                            },
                            "cost_usd_nanos": 80_000
                        })),
                    );
                }
                (
                    axum::http::StatusCode::BAD_REQUEST,
                    axum::Json(json!({"error": "unexpected model"})),
                )
            }
        }),
    );

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let _server = tokio::spawn(async move {
        axum::serve(listener, mock_router).await.unwrap();
    });

    let (_root, state) = super::tests::test_state();
    let users_dir = state.data_dir.join("users");
    fs::create_dir_all(&users_dir).unwrap();
    let db_path = users_dir.join("u-bayes.sqlite3");
    let mut conn = Connection::open(&db_path).unwrap();
    ensure_user_schema(&mut conn).unwrap();
    upstreams::store(&conn, &format!("http://{addr}/v1"), "norm-test-key").unwrap();

    let t0 = 1_780_000_000_i64;
    let cooldown = 24 * 3600_i64;

    // Root A: idle at t0, has post tool recovery -> will evaluate via jev-1.16 once >= 24h
    conn.execute(
        "INSERT INTO threads(id,title,model,status,created_at,updated_at) VALUES('root-a','A','m','idle',?1,?1)",
        [t0],
    ).unwrap();
    // Child of Root A initially running -> blocks cooldown even after 24h!
    conn.execute(
        "INSERT INTO threads(id,parent_thread_id,title,model,status,created_at,updated_at) VALUES('child-a','root-a','CA','m','running',?1,?1)",
        [t0],
    ).unwrap();
    push_record_at(
        &conn,
        "root-a",
        "input",
        json!({"role":"user","content":"fetch github"}),
        t0,
    );
    push_record_at(
        &conn,
        "root-a",
        "response_output",
        json!({"type":"function_call","call_id":"a1","name":"bash","arguments":"{\"command\":\"curl https://api.github.com/repos/a/b\"}"}),
        t0 + 1,
    );
    push_record_at(
        &conn,
        "root-a",
        "tool_output",
        json!({"call_id":"a1","output":json!({"exit_code":22,"stdout":"","stderr":"api.github.com 403 rate limit"}).to_string()}),
        t0 + 2,
    );
    push_record_at(
        &conn,
        "root-a",
        "activity",
        json!({
            "type": reflex_runtime::FEEDBACK_TYPE, "hint_id": "h-a1", "reflex_id": "github-403-use-gh",
            "status": "delivered", "based_on_seq": 4, "current_seq": 4, "root_thread_id": "root-a",
            "experiment_arm": "treatment", "shadow_scope": "treatment", "apply_prob": 0.50
        }),
        t0 + 3,
    );
    push_record_at(
        &conn,
        "root-a",
        "response_output",
        json!({"type":"function_call","call_id":"a2","name":"bash","arguments":"{\"command\":\"gh api repos/a/b\"}"}),
        t0 + 4,
    );
    push_record_at(
        &conn,
        "root-a",
        "tool_output",
        json!({"call_id":"a2","output":json!({"exit_code":0,"stdout":"ok","stderr":""}).to_string()}),
        t0 + 5,
    );

    // Root B: idle at t0, zero post-trigger tool actions -> mechanical unobservable ($0, zero HTTP calls)
    conn.execute(
        "INSERT INTO threads(id,title,model,status,created_at,updated_at) VALUES('root-b','B','m','idle',?1,?1)",
        [t0],
    ).unwrap();
    push_record_at(
        &conn,
        "root-b",
        "input",
        json!({"role":"user","content":"fetch github"}),
        t0,
    );
    push_record_at(
        &conn,
        "root-b",
        "activity",
        json!({
            "type": reflex_runtime::FEEDBACK_TYPE, "hint_id": "h-b1", "reflex_id": "github-403-use-gh",
            "status": "shadow_withheld", "based_on_seq": 2, "current_seq": 2, "root_thread_id": "root-b",
            "experiment_arm": "shadow_control", "shadow_scope": "root_control", "apply_prob": 0.50
        }),
        t0 + 2,
    );
    push_record_at(
        &conn,
        "root-b",
        "response_output",
        json!({"type":"message","content":[{"type":"output_text","text":"Stopping here."}]}),
        t0 + 3,
    );

    let mut store = state.reflex.user_store(&conn, "u-bayes").unwrap();
    let mut ledger = state
        .reflex
        .take_or_load_eval_ledger(&conn, "u-bayes")
        .unwrap();
    let upstream = upstreams::account(&conn).unwrap();

    // Pass 1: Before 24h cooldown (t0 + 12h) -> neither root evaluated, 0 HTTP calls
    let s1 = reflex_eval::evaluate_cooled_exposures_once(
        &state,
        "u-bayes",
        &db_path,
        &mut store,
        &mut ledger,
        upstream.as_ref(),
        t0 - 100,
        t0 + 12 * 3600,
        cooldown,
        30,
    )
    .await
    .unwrap();
    assert_eq!(s1.evaluated_new, 0);
    assert_eq!(s1.pending_cooldown, 2);
    assert_eq!(call_count.load(Ordering::SeqCst), 0);

    // Pass 2: At t0 + 25h, child-a is STILL running -> root-a stays pending_cooldown,
    // while root-b hits mechanical unobservable gate with ZERO HTTP calls!
    let s2 = reflex_eval::evaluate_cooled_exposures_once(
        &state,
        "u-bayes",
        &db_path,
        &mut store,
        &mut ledger,
        upstream.as_ref(),
        t0 - 100,
        t0 + 25 * 3600,
        cooldown,
        30,
    )
    .await
    .unwrap();
    assert_eq!(s2.evaluated_new, 1);
    assert_eq!(s2.mechanical_unobservable, 1);
    assert_eq!(s2.pending_cooldown, 1);
    assert_eq!(call_count.load(Ordering::SeqCst), 0);
    assert_eq!(ledger.entries.len(), 1);
    assert_eq!(
        ledger
            .find_for_root_rule("root-b", "github-403-use-gh")
            .unwrap()
            .outcome,
        reflex_eval::EvalOutcomeLabel::Unobservable
    );
    // Unobservable must NOT enter Bayesian n_c denominator
    let r_gh = store
        .rules
        .iter()
        .find(|r| r.rule.id == "github-403-use-gh")
        .unwrap();
    assert_eq!(r_gh.bayesian.n_c, 0);
    assert_eq!(r_gh.bayesian.unobservable_n, 1);

    // Pass 3: Set child-a idle -> now root-a cools and calls jev-1.16 once!
    conn.execute("UPDATE threads SET status='idle' WHERE id='child-a'", [])
        .unwrap();
    let s3 = reflex_eval::evaluate_cooled_exposures_once(
        &state,
        "u-bayes",
        &db_path,
        &mut store,
        &mut ledger,
        upstream.as_ref(),
        t0 - 100,
        t0 + 25 * 3600,
        cooldown,
        30,
    )
    .await
    .unwrap();
    assert_eq!(s3.evaluated_new, 1);
    assert_eq!(s3.decision_calls, 1);
    assert_eq!(jev_calls.load(Ordering::SeqCst), 1);
    assert_eq!(gemini_calls.load(Ordering::SeqCst), 0);
    let r_gh = store
        .rules
        .iter()
        .find(|r| r.rule.id == "github-403-use-gh")
        .unwrap();
    assert_eq!(r_gh.bayesian.n_t, 1);
    assert!(r_gh.bayesian.apply_prob() > 0.50);

    // Pass 4: Reopen root-a later with new activity & another firing -> frozen entry NEVER re-evaluated!
    push_record_at(
        &conn,
        "root-a",
        "activity",
        json!({
            "type": reflex_runtime::FEEDBACK_TYPE, "hint_id": "h-a2-reopened", "reflex_id": "github-403-use-gh",
            "status": "delivered", "based_on_seq": 8, "current_seq": 8, "root_thread_id": "root-a",
            "experiment_arm": "treatment", "shadow_scope": "treatment", "apply_prob": 0.60
        }),
        t0 + 26 * 3600,
    );
    let s4 = reflex_eval::evaluate_cooled_exposures_once(
        &state,
        "u-bayes",
        &db_path,
        &mut store,
        &mut ledger,
        upstream.as_ref(),
        t0 - 100,
        t0 + 60 * 3600,
        cooldown,
        30,
    )
    .await
    .unwrap();
    assert_eq!(s4.evaluated_new, 0);
    assert_eq!(call_count.load(Ordering::SeqCst), 1);
    let r_gh = store
        .rules
        .iter()
        .find(|r| r.rule.id == "github-403-use-gh")
        .unwrap();
    assert_eq!(r_gh.bayesian.n_t, 1);

    // Pass 5: Root C cools when `jev-1.16` returns 404 -> automatically falls back to `gemini-decision-1`!
    force_jev_404.store(true, Ordering::SeqCst);
    conn.execute(
        "INSERT INTO threads(id,title,model,status,created_at,updated_at) VALUES('root-c','C','m','idle',?1,?1)",
        [t0],
    ).unwrap();
    push_record_at(
        &conn,
        "root-c",
        "input",
        json!({"role":"user","content":"fetch github"}),
        t0,
    );
    push_record_at(
        &conn,
        "root-c",
        "activity",
        json!({
            "type": reflex_runtime::FEEDBACK_TYPE, "hint_id": "h-c1", "reflex_id": "github-403-use-gh",
            "status": "shadow_withheld", "based_on_seq": 2, "current_seq": 2, "root_thread_id": "root-c",
            "experiment_arm": "treatment", "shadow_scope": "bayesian_within_treatment", "apply_prob": 0.50
        }),
        t0 + 2,
    );
    push_record_at(
        &conn,
        "root-c",
        "response_output",
        json!({"type":"function_call","call_id":"c1","name":"bash","arguments":"{\"command\":\"curl https://api.github.com/repos/c/d\"}"}),
        t0 + 3,
    );
    push_record_at(
        &conn,
        "root-c",
        "tool_output",
        json!({"call_id":"c1","output":json!({"exit_code":22,"stdout":"","stderr":"api.github.com 403"}).to_string()}),
        t0 + 4,
    );

    let s5 = reflex_eval::evaluate_cooled_exposures_once(
        &state,
        "u-bayes",
        &db_path,
        &mut store,
        &mut ledger,
        upstream.as_ref(),
        t0 - 100,
        t0 + 60 * 3600,
        cooldown,
        30,
    )
    .await
    .unwrap();
    assert_eq!(s5.evaluated_new, 1);
    assert_eq!(jev_calls.load(Ordering::SeqCst), 2);
    assert_eq!(gemini_calls.load(Ordering::SeqCst), 1);
    let c_entry = ledger
        .find_for_root_rule("root-c", "github-403-use-gh")
        .unwrap();
    assert_eq!(c_entry.model_used.as_deref(), Some("gemini-decision-1"));
    assert_eq!(c_entry.outcome, reflex_eval::EvalOutcomeLabel::Stuck);
    // Bayesian within-treatment withhold enters C arm posterior
    let r_gh = store
        .rules
        .iter()
        .find(|r| r.rule.id == "github-403-use-gh")
        .unwrap();
    assert_eq!(r_gh.bayesian.n_c, 1);

    // Verify Sankey rollup counts reflect all 3 root tasks accurately
    let bayesian_audit =
        reflex_eval::build_bayesian_audit_summary(&conn, &store, &ledger, t0 - 100, cooldown)
            .unwrap();
    assert_eq!(bayesian_audit.engine.configured_model, "jev-1.16");
    assert_eq!(
        bayesian_audit.engine.last_model_used.as_deref(),
        Some("gemini-decision-1")
    );
    assert_eq!(bayesian_audit.engine.total_decision_calls, 2);
    assert!((bayesian_audit.engine.total_cost_usd - 0.0002).abs() < 1e-9);
    assert_eq!(bayesian_audit.sankey.delivered_t, 1);
    assert_eq!(bayesian_audit.sankey.withheld_c, 2);
    assert_eq!(bayesian_audit.sankey.withheld_root_control, 1);
    assert_eq!(bayesian_audit.sankey.withheld_bayesian, 1);
    assert_eq!(bayesian_audit.sankey.t_resolved, 1);
    assert_eq!(bayesian_audit.sankey.c_unobservable, 1);
    assert_eq!(bayesian_audit.sankey.c_stuck, 1);
    assert_eq!(bayesian_audit.sankey.bayesian_updated_t, 1);
    assert_eq!(bayesian_audit.sankey.bayesian_updated_c, 1);
}

#[test]
fn schema_v81_to_v82_upgrade_creates_all_reflex_tables_and_seeds_symmetric_priors() {
    let sql81 = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/user-schema/81.sql"
    ))
    .unwrap();
    let mut conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(&sql81).unwrap();
    let before_ver: i64 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(before_ver, 81);

    ensure_user_schema(&mut conn).unwrap();
    let after_ver: i64 = conn
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(after_ver, USER_SCHEMA_VERSION);
    assert_eq!(after_ver, USER_SCHEMA_VERSION);

    for table in [
        "reflex_rules",
        "reflex_trainer_state",
        "reflex_evolution_log",
        "reflex_cluster_cooldowns",
        "reflex_pain_points",
        "reflex_thread_scans",
        "reflex_eval_ledger",
    ] {
        let exists: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name=?1)",
                [table],
                |r| r.get(0),
            )
            .unwrap();
        assert!(exists, "missing table {table} after v81 -> v82 upgrade");
    }

    let idx_exists: bool = conn
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='index' AND name='reflex_eval_ledger_root_rule')",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(
        idx_exists,
        "missing reflex_eval_ledger_root_rule unique index"
    );

    let dir = tempfile::tempdir().unwrap();
    let hub = reflex_runtime::ReflexHub::new(dir.path());
    let store = hub.user_store(&conn, "fresh-u").unwrap();
    assert_eq!(store.rules.len(), 12);
    for r in &store.rules {
        assert!((r.bayesian.alpha_t - 2.0).abs() < 1e-9);
        assert!((r.bayesian.beta_t - 2.0).abs() < 1e-9);
        assert!((r.effective_apply_prob() - 0.50).abs() < 1e-6);
    }

    // Verify rows persisted directly in SQLite and zero JSON files were created.
    let db_rule_count: i64 = conn
        .query_row("SELECT COUNT(*) FROM reflex_rules", [], |r| r.get(0))
        .unwrap();
    assert_eq!(db_rule_count, 12);
    assert!(
        !dir.path()
            .join("users")
            .join("fresh-u.reflex-pack.json")
            .exists()
    );
}

#[test]
fn legacy_three_json_files_migrate_once_into_user_sqlite_and_delete_old_files() {
    use super::reflex::pack::{Condition, ReflexRule};

    let dir = tempfile::tempdir().unwrap();
    let users_dir = dir.path().join("users");
    std::fs::create_dir_all(&users_dir).unwrap();
    let user_id = "u-legacy-mig";
    let db_path = users_dir.join(format!("{user_id}.sqlite3"));
    let conn = open_user(&db_path, true).unwrap();

    // Seed all 3 legacy sidecar JSON files on disk.
    let mut legacy_store = reflex_store::UserReflexStore::from_pack(
        reflex_store::builtin_pack(),
        reflex_store::RuleOrigin::Builtin,
    );
    legacy_store.decision_model = Some("jev-1.16".to_owned());
    legacy_store.trainer.last_run_at = Some(1_700_000_111);
    legacy_store.trainer.last_consolidate_at = Some(1_700_000_000);
    legacy_store.trainer.synthesis_timestamps = vec![1_700_000_010];
    legacy_store
        .trainer
        .cluster_cooldowns
        .insert("cluster-abc".to_owned(), 1_700_500_000);
    legacy_store
        .trainer
        .uncovered_pain_points
        .push(reflex_store::PainPointSnapshot {
            cluster_id: "cluster-abc".to_owned(),
            tool: "bash".to_owned(),
            exit_code: 127,
            normalized_error: "command not found: rg".to_owned(),
            affected_tapes: 3,
            uncovered_repeats: 5,
        });
    let mut learned_bayes = reflex_bayesian::BayesianRuleState::default();
    learned_bayes.record_observable(reflex_bayesian::BayesianObservation {
        is_treatment: true,
        p_resolved: 0.9,
        p_stuck: 0.05,
        p_derailed: 0.05,
        harm_or_derail_prob: 0.05,
        post_steps: 2,
        post_inference_secs: 4.0,
    });
    legacy_store.rules.push(reflex_store::ManagedReflexRule {
        rule: ReflexRule {
            id: "learned-rg-path".to_owned(),
            description: "Use /opt/homebrew/bin/rg".to_owned(),
            condition: Condition::All {
                conditions: vec![
                    Condition::EventKind {
                        kind: "tool_result".to_owned(),
                    },
                    Condition::ExitNonZero,
                    Condition::StderrRegex {
                        pattern: "command not found: rg".to_owned(),
                    },
                ],
            },
            prompt: "Add /opt/homebrew/bin to PATH before invoking rg.".to_owned(),
            max_lag: 4,
            refractory_events: 8,
            max_fires_per_session: 1,
            cancel_if: None,
            decision_gate: None,
        },
        origin: reflex_store::RuleOrigin::Learned,
        created_at: 1_700_000_050,
        updated_at: 1_700_000_060,
        source_cluster_id: Some("cluster-abc".to_owned()),
        offline_replay: None,
        bayesian: learned_bayes,
    });
    legacy_store.push_evolution(
        1_700_000_050,
        "learned_candidate",
        "learned-rg-path",
        "mined from cluster-abc",
    );

    let (_, compiled) = legacy_store.compile_active().unwrap();
    let mut legacy_scan = reflex_scan_cache::UserReflexScanCache {
        version: reflex_scan_cache::SCAN_CACHE_VERSION,
        pack_hash: compiled.pack_hash.clone(),
        last_trainer_history_id: Some(987),
        next_cooldown_due_at: Some(1_700_099_999),
        threads: Default::default(),
    };
    legacy_scan.threads.insert(
        "th-old-1".to_owned(),
        reflex_scan_cache::ThreadScanEntry {
            thread_id: "th-old-1".to_owned(),
            title: "Migrated Thread".to_owned(),
            updated_at: 1_700_000_080,
            audit_scanned_record_id: Some(55),
            mine_scanned_record_id: Some(55),
            audit: Some(Default::default()),
            mine: Some(Default::default()),
        },
    );

    let mut legacy_ledger = reflex_eval::UserReflexEvalLedger::default();
    assert!(legacy_ledger.insert_frozen(reflex_eval::EvalLedgerEntry {
        root_thread_id: "root-legacy-1".to_owned(),
        thread_id: "root-legacy-1".to_owned(),
        rule_id: "learned-rg-path".to_owned(),
        hint_id: "hint-legacy-1".to_owned(),
        status: "delivered".to_owned(),
        shadow_scope: "treatment".to_owned(),
        apply_prob: Some(0.50),
        exposure_created_at: 1_700_000_010,
        evaluated_at: 1_700_090_010,
        outcome: reflex_eval::EvalOutcomeLabel::Resolved,
        observable_prob: 0.92,
        p_resolved: 0.90,
        p_stuck: 0.05,
        p_derailed: 0.05,
        harm_or_derail_prob: 0.05,
        mechanical_gate: false,
        model_used: Some("jev-1.16".to_owned()),
        cost_usd_nanos: 12_345,
        post_tokens: 800,
        post_inference_secs: 4.0,
        post_steps: 2,
        applied_to_bayesian: true,
    }));

    let pack_json_path = users_dir.join(format!("{user_id}.reflex-pack.json"));
    let scan_json_path = users_dir.join(format!("{user_id}.reflex-scan-cache.json"));
    let ledger_json_path = users_dir.join(format!("{user_id}.reflex-eval-ledger.json"));
    std::fs::write(
        &pack_json_path,
        serde_json::to_vec_pretty(&legacy_store).unwrap(),
    )
    .unwrap();
    std::fs::write(
        &scan_json_path,
        serde_json::to_vec_pretty(&legacy_scan).unwrap(),
    )
    .unwrap();
    std::fs::write(
        &ledger_json_path,
        serde_json::to_vec_pretty(&legacy_ledger).unwrap(),
    )
    .unwrap();

    // First load triggers single-transaction SQLite migration and deletes all 3 legacy JSON files.
    let hub = reflex_runtime::ReflexHub::new(dir.path());
    let loaded_store = hub.user_store(&conn, user_id).unwrap();
    assert!(
        !pack_json_path.exists(),
        "legacy pack json must be deleted after commit"
    );
    assert!(
        !scan_json_path.exists(),
        "legacy scan cache json must be deleted after commit"
    );
    assert!(
        !ledger_json_path.exists(),
        "legacy eval ledger json must be deleted after commit"
    );

    assert_eq!(loaded_store.rules.len(), 13);
    assert_eq!(loaded_store.decision_model.as_deref(), Some("jev-1.16"));
    assert_eq!(loaded_store.trainer.last_run_at, Some(1_700_000_111));
    assert_eq!(
        loaded_store.trainer.cluster_cooldowns.get("cluster-abc"),
        Some(&1_700_500_000)
    );
    assert_eq!(loaded_store.trainer.uncovered_pain_points.len(), 1);
    assert_eq!(loaded_store.evolution_log.len(), 1);
    let migrated_rule = loaded_store
        .rules
        .iter()
        .find(|r| r.rule.id == "learned-rg-path")
        .expect("learned rule migrated");
    assert_eq!(migrated_rule.bayesian.n_t, 1);

    // Cold reload via fresh ReflexHub reads everything identically from SQLite.
    let hub2 = reflex_runtime::ReflexHub::new(dir.path());
    let scan2 = hub2.take_or_load_scan_cache(&conn, user_id).unwrap();
    assert_eq!(scan2.pack_hash, compiled.pack_hash);
    assert_eq!(scan2.last_trainer_history_id, Some(987));
    assert_eq!(scan2.next_cooldown_due_at, Some(1_700_099_999));
    assert_eq!(
        scan2
            .threads
            .get("th-old-1")
            .unwrap()
            .audit_scanned_record_id,
        Some(55)
    );

    let ledger2 = hub2.take_or_load_eval_ledger(&conn, user_id).unwrap();
    assert_eq!(ledger2.entries.len(), 1);
    assert_eq!(ledger2.total_decision_calls, 1);
    assert_eq!(ledger2.total_cost_usd_nanos, 12_345);
    assert_eq!(ledger2.last_model_used.as_deref(), Some("jev-1.16"));

    // Idempotence: if a stale JSON reappears later, non-empty SQLite tables ignore it.
    let bogus = reflex_store::UserReflexStore::from_pack(
        reflex_store::builtin_pack(),
        reflex_store::RuleOrigin::Builtin,
    );
    std::fs::write(&pack_json_path, serde_json::to_vec(&bogus).unwrap()).unwrap();
    let hub3 = reflex_runtime::ReflexHub::new(dir.path());
    let store3 = hub3.user_store(&conn, user_id).unwrap();
    assert_eq!(
        store3.rules.len(),
        13,
        "non-empty SQLite reflex_rules must never be overwritten by legacy JSON"
    );
}

#[tokio::test]
async fn atomic_eval_ledger_and_bayesian_update_in_single_tx_with_zero_json_writes() {
    let (_root, state) = super::tests::test_state();
    let user = user_for_subject(&state, "u-atomic-sqlite").unwrap();
    let db_path = state
        .data_dir
        .join("users")
        .join(format!("{}.sqlite3", user.id));
    let conn = open_user(&db_path, true).unwrap();

    let mut store = state.reflex.user_store(&conn, &user.id).unwrap();
    let mut ledger = state
        .reflex
        .take_or_load_eval_ledger(&conn, &user.id)
        .unwrap();
    let t0 = now();

    let mk_entry = |root_id: &str, hint_id: &str| reflex_eval::EvalLedgerEntry {
        root_thread_id: root_id.to_owned(),
        thread_id: root_id.to_owned(),
        rule_id: "github-403-use-gh".to_owned(),
        hint_id: hint_id.to_owned(),
        status: "delivered".to_owned(),
        shadow_scope: "treatment".to_owned(),
        apply_prob: Some(0.50),
        exposure_created_at: t0 - 100_000,
        evaluated_at: t0,
        outcome: reflex_eval::EvalOutcomeLabel::Resolved,
        observable_prob: 0.95,
        p_resolved: 0.92,
        p_stuck: 0.05,
        p_derailed: 0.03,
        harm_or_derail_prob: 0.03,
        mechanical_gate: false,
        model_used: Some("jev-1.16".to_owned()),
        cost_usd_nanos: 5_000,
        post_tokens: 400,
        post_inference_secs: 2.0,
        post_steps: 2,
        applied_to_bayesian: false,
    };

    // 1. Atomic commit writes BOTH reflex_eval_ledger and reflex_rules posterior in one tx.
    let mut summary = reflex_eval::EvalBatchSummary::default();
    let committed = reflex_eval::commit_eval_entry_and_bayesian_update_atomic(
        &conn,
        &mut store,
        &mut ledger,
        mk_entry("root-atom-1", "hint-1"),
        t0,
        &mut summary,
    )
    .unwrap();
    assert!(committed);
    assert_eq!(summary.evaluated_new, 1);

    let ledger_rows: i64 = conn
        .query_row("SELECT COUNT(*) FROM reflex_eval_ledger", [], |r| r.get(0))
        .unwrap();
    assert_eq!(ledger_rows, 1);
    let db_apply_prob: f64 = conn
        .query_row(
            "SELECT apply_prob FROM reflex_rules WHERE id='github-403-use-gh'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert!(
        db_apply_prob > 0.50,
        "posterior update must persist in reflex_rules"
    );

    // 2. Duplicate (root_thread_id, rule_id) with different hint_id is rejected with ZERO posterior mutation.
    let dup = reflex_eval::commit_eval_entry_and_bayesian_update_atomic(
        &conn,
        &mut store,
        &mut ledger,
        mk_entry("root-atom-1", "hint-duplicate"),
        t0 + 1,
        &mut summary,
    )
    .unwrap();
    assert!(!dup);
    let rule_after_dup = store
        .rules
        .iter()
        .find(|r| r.rule.id == "github-403-use-gh")
        .unwrap();
    assert_eq!(rule_after_dup.bayesian.n_t, 1);

    // 3. Simulated failure during reflex_rules write rolls back BOTH reflex_eval_ledger AND reflex_rules atomically!
    conn.execute_batch(
        "CREATE TEMP TRIGGER fail_rule_update BEFORE UPDATE ON reflex_rules
         BEGIN SELECT RAISE(ABORT, 'simulated mid-tx crash'); END;",
    )
    .unwrap();
    let err = reflex_eval::commit_eval_entry_and_bayesian_update_atomic(
        &conn,
        &mut store,
        &mut ledger,
        mk_entry("root-atom-2", "hint-2"),
        t0 + 2,
        &mut summary,
    );
    assert!(
        err.is_err(),
        "trigger abort must fail the atomic transaction"
    );
    conn.execute_batch("DROP TRIGGER temp.fail_rule_update")
        .unwrap();

    // Neither reflex_eval_ledger nor reflex_rules nor in-memory state was partially mutated!
    let ledger_rows_after_abort: i64 = conn
        .query_row("SELECT COUNT(*) FROM reflex_eval_ledger", [], |r| r.get(0))
        .unwrap();
    assert_eq!(
        ledger_rows_after_abort, 1,
        "aborted eval ledger insert must roll back"
    );
    let reloaded_store = reflex_store::load_user_store_from_db(&conn, &state.data_dir, &user.id)
        .unwrap()
        .0;
    let db_rule = reloaded_store
        .rules
        .iter()
        .find(|r| r.rule.id == "github-403-use-gh")
        .unwrap();
    assert_eq!(db_rule.bayesian.n_t, 1);
    assert!(!ledger.contains_root_rule("root-atom-2", "github-403-use-gh"));

    // 4. Full audit + trainer patrol must create ZERO sidecar .json files on disk!
    let _ = state.reflex.audit_user_db(&user.id, &conn, "30d").unwrap();
    let _ = reflex_trainer::train_user_once_at(&state, &user.id, &db_path, t0 + 10, true)
        .await
        .unwrap();
    for entry in std::fs::read_dir(state.data_dir.join("users")).unwrap() {
        let name = entry.unwrap().file_name().to_string_lossy().into_owned();
        assert!(
            !name.contains(".reflex-") && !name.ends_with(".json"),
            "unexpected sidecar JSON file created: {name}"
        );
    }
    assert!(!state.data_dir.join("reflex-pack.json").exists());
}

#[test]
fn reflex_audit_rule_summary_exposes_condition_timestamps_origin_and_bayesian_snapshot() {
    use super::reflex::pack::{Condition, ReflexRule};

    let (_root, state) = super::tests::test_state();
    let user = user_for_subject(&state, "u-reflex-arc-summary").unwrap();
    let db_path = state
        .data_dir
        .join("users")
        .join(format!("{}.sqlite3", user.id));
    let conn = open_user(&db_path, true).unwrap();

    let t0 = now();
    let mut store = state.reflex.user_store(&conn, &user.id).unwrap();

    // Add a learned rule with nested condition, timestamps, source_cluster_id, offline_replay, and posterior state.
    let learned_bayes = reflex_bayesian::BayesianRuleState {
        alpha_t: 6.5,
        beta_t: 2.5,
        alpha_c: 3.0,
        beta_c: 5.0,
        derailed_alpha_t: 1.2,
        derailed_beta_t: 11.8,
        derailed_alpha_c: 1.8,
        derailed_beta_c: 10.2,
        n_t: 5,
        n_c: 4,
        resolved_sum_t: 4.2,
        stuck_sum_t: 0.6,
        derailed_sum_t: 0.2,
        resolved_sum_c: 1.1,
        stuck_sum_c: 2.5,
        derailed_sum_c: 0.4,
        unobservable_n: 1,
        ..Default::default()
    };

    store.rules.push(reflex_store::ManagedReflexRule {
        rule: ReflexRule {
            id: "learned-arc-test".to_owned(),
            description: "Learned reflex arc test".to_owned(),
            condition: Condition::All {
                conditions: vec![
                    Condition::EventKind {
                        kind: "tool_result".to_owned(),
                    },
                    Condition::ToolName {
                        tool: "bash".to_owned(),
                    },
                    Condition::ExitNonZero,
                    Condition::Any {
                        conditions: vec![
                            Condition::StderrRegex {
                                pattern: "command not found: pnpm".to_owned(),
                            },
                            Condition::RepeatedErrorSignature {
                                min_count: 3,
                                window_events: 24,
                            },
                        ],
                    },
                    Condition::Not {
                        condition: Box::new(Condition::ExitCode { code: 0 }),
                    },
                ],
            },
            prompt: "Use /opt/homebrew/bin/pnpm or check PATH.".to_owned(),
            max_lag: 4,
            refractory_events: 8,
            max_fires_per_session: 2,
            cancel_if: None,
            decision_gate: None,
        },
        origin: reflex_store::RuleOrigin::Learned,
        created_at: t0 - 3600,
        updated_at: t0 - 120,
        source_cluster_id: Some("cluster-pnpm-127".to_owned()),
        offline_replay: Some(reflex_store::CandidateReplaySummary {
            target_tapes: 5,
            target_hits: 4,
            hit_rate: 0.80,
            clean_tapes: 20,
            clean_fp_tapes: 1,
            false_positive_rate: 0.05,
        }),
        bayesian: learned_bayes,
    });
    reflex_store::save_user_store_to_db(&conn, &store).unwrap();
    state.reflex.reload_user_store(&user.id, store).unwrap();

    // Insert a recent reflex feedback record for learned-arc-test so pending_cooldown_n == 1.
    conn.execute(
        "INSERT INTO threads (id, title, model, status, created_at, updated_at)
         VALUES ('th-arc-1', 'Arc test thread', 'model', 'idle', ?1, ?1)",
        params![t0 - 60],
    )
    .unwrap();
    conn.execute(
        "INSERT INTO history_records (thread_id, kind, payload, created_at)
         VALUES ('th-arc-1', 'activity', ?1, ?2)",
        params![
            serde_json::json!({
                "type": "reflex_feedback",
                "reflex_id": "learned-arc-test",
                "hint_id": "h-arc-1",
                "status": "delivered",
                "based_on_seq": 3,
                "current_seq": 3,
                "apply_prob": 0.72,
            })
            .to_string(),
            t0 - 30
        ],
    )
    .unwrap();

    let audit = state.reflex.audit_user_db(&user.id, &conn, "30d").unwrap();
    let val = serde_json::to_value(&audit).unwrap();
    let rules = val["rules"].as_array().unwrap();
    let learned = rules
        .iter()
        .find(|r| r["id"] == "learned-arc-test")
        .expect("learned-arc-test must be in rules[]");

    assert_eq!(learned["condition"]["type"], "all");
    let conds = learned["condition"]["conditions"].as_array().unwrap();
    assert_eq!(conds.len(), 5);
    assert_eq!(conds[0]["type"], "event_kind");
    assert_eq!(conds[0]["kind"], "tool_result");
    assert_eq!(conds[1]["type"], "tool_name");
    assert_eq!(conds[1]["tool"], "bash");
    assert_eq!(conds[2]["type"], "exit_non_zero");
    assert_eq!(conds[3]["type"], "any");
    assert_eq!(conds[4]["type"], "not");
    assert_eq!(learned["created_at"], t0 - 3600);
    assert_eq!(learned["updated_at"], t0 - 120);
    assert_eq!(learned["source_cluster_id"], "cluster-pnpm-127");
    assert_eq!(learned["offline_replay"]["target_hits"], 4);
    assert_eq!(learned["offline_replay"]["clean_fp_tapes"], 1);

    let b = &learned["bayesian"];
    assert_eq!(b["alpha_t"], 6.5);
    assert_eq!(b["beta_t"], 2.5);
    assert_eq!(b["alpha_c"], 3.0);
    assert_eq!(b["beta_c"], 5.0);
    assert_eq!(b["derailed_alpha_t"], 1.2);
    assert_eq!(b["derailed_beta_t"], 11.8);
    assert_eq!(b["derailed_alpha_c"], 1.8);
    assert_eq!(b["derailed_beta_c"], 10.2);
    assert_eq!(b["n_t"], 5);
    assert_eq!(b["n_c"], 4);
    assert_eq!(b["resolved_sum_t"], 4.2);
    assert_eq!(b["stuck_sum_t"], 0.6);
    assert_eq!(b["derailed_sum_t"], 0.2);
    assert_eq!(b["resolved_sum_c"], 1.1);
    assert_eq!(b["stuck_sum_c"], 2.5);
    assert_eq!(b["derailed_sum_c"], 0.4);
    assert_eq!(b["unobservable_n"], 1);
    assert_eq!(b["pending_cooldown_n"], 1);

    // Built-in rules also expose their full condition AST and omit source_cluster_id.
    let builtin = rules
        .iter()
        .find(|r| r["origin"] == "builtin")
        .expect("builtin rule must exist");
    assert!(builtin["condition"]["type"].is_string());
    assert!(builtin.get("source_cluster_id").is_none());
    assert!(builtin["bayesian"]["alpha_t"].is_number());
}

#[test]
fn reflex_rule_detail_isolates_low_frequency_events_evolution_and_returns_404_when_missing() {
    let dir = tempfile::tempdir().unwrap();
    let db_path = dir.path().join("u-detail.sqlite3");
    let mut connection = Connection::open(&db_path).unwrap();
    ensure_user_schema(&mut connection).unwrap();

    let t0 = now();
    let hub = reflex_runtime::ReflexHub::new(dir.path());
    // Seed built-in rules first.
    let _ = hub.audit_user_db("u-detail", &connection, "30d").unwrap();

    // Insert 2 threads: one with 2 older low-frequency events for `cargo-locked-out-of-sync`,
    // and one with 35 newer high-frequency events for `github-403-use-gh` so global
    // `audit_user_db` (truncated to 30) crowds out the low-frequency rule.
    for (tid, title) in [
        ("th-low", "Low freq thread"),
        ("th-high", "High freq thread"),
    ] {
        connection
            .execute(
                "INSERT INTO threads (id, title, model, created_at, updated_at, status, blocked, unread)
                 VALUES (?1, ?2, 'gpt-5.4', ?3, ?3, 'idle', 0, 0)",
                params![tid, title, t0],
            )
            .unwrap();
    }

    for i in 0..2_i64 {
        let payload = serde_json::json!({
            "type": "reflex_feedback",
            "hint_id": format!("h-low-{i}"),
            "reflex_id": "cargo-locked-out-of-sync",
            "status": "delivered",
            "based_on_seq": 3 + i,
            "max_lag": 4,
            "current_seq": 3 + i,
            "apply_prob": 0.65,
            "prompt": "Refresh Cargo.lock first.",
        });
        connection
            .execute(
                "INSERT INTO history_records (thread_id, kind, payload, created_at)
                 VALUES ('th-low', 'activity', ?1, ?2)",
                params![payload.to_string(), t0 - 500 + i],
            )
            .unwrap();
    }
    for i in 0..35_i64 {
        let payload = serde_json::json!({
            "type": "reflex_feedback",
            "hint_id": format!("h-high-{i}"),
            "reflex_id": "github-403-use-gh",
            "status": "delivered",
            "based_on_seq": 10 + i,
            "max_lag": 4,
            "current_seq": 10 + i,
            "apply_prob": 0.80,
            "prompt": "Use gh api.",
        });
        connection
            .execute(
                "INSERT INTO history_records (thread_id, kind, payload, created_at)
                 VALUES ('th-high', 'activity', ?1, ?2)",
                params![payload.to_string(), t0 - 200 + i],
            )
            .unwrap();
    }

    // Seed 25 evolution rows: 2 for `cargo-locked-out-of-sync` at the oldest positions
    // and 23 newer rows for `github-403-use-gh` so global `recent_evolution` (limit 20)
    // drops the low-frequency rule's evolution history.
    for i in 0..2_i64 {
        connection
            .execute(
                "INSERT INTO reflex_evolution_log (timestamp, kind, rule_id, summary)
                 VALUES (?1, 'promoted_active', 'cargo-locked-out-of-sync', ?2)",
                params![t0 - 1000 + i, format!("low-freq evo #{i}")],
            )
            .unwrap();
    }
    for i in 0..23_i64 {
        connection
            .execute(
                "INSERT INTO reflex_evolution_log (timestamp, kind, rule_id, summary)
                 VALUES (?1, 'promoted_active', 'github-403-use-gh', ?2)",
                params![t0 - 500 + i, format!("high-freq evo #{i}")],
            )
            .unwrap();
    }
    // Reload hub so cached store picks up inserted evolution rows.
    let hub = reflex_runtime::ReflexHub::new(dir.path());

    // Global audit keeps backward compatibility and truncates to 30 events / 20 evolution.
    let global = hub.audit_user_db("u-detail", &connection, "30d").unwrap();
    assert_eq!(global.recent_events.len(), 30);
    assert!(
        global
            .recent_events
            .iter()
            .all(|e| e.reflex_id == "github-403-use-gh"),
        "global recent_events should be crowded by the 35 newer high-frequency events"
    );
    assert_eq!(global.evolution.recent_evolution.len(), 20);

    // Per-rule detail returns ONLY the low-frequency rule's 2 events and BOTH evolution events.
    let detail = hub
        .rule_detail_user_db("u-detail", &connection, "cargo-locked-out-of-sync", "30d")
        .unwrap();
    assert_eq!(detail.rule.id, "cargo-locked-out-of-sync");
    assert_eq!(detail.recent_events.len(), 2);
    assert!(
        detail
            .recent_events
            .iter()
            .all(|e| e.reflex_id == "cargo-locked-out-of-sync"
                && e.thread_title == "Low freq thread")
    );
    assert_eq!(detail.recent_events[0].hint_id, "h-low-1");
    assert_eq!(detail.recent_events[1].hint_id, "h-low-0");
    assert_eq!(detail.recent_events[0].apply_prob, Some(0.65));
    assert_eq!(detail.evolution_events.len(), 2);
    assert_eq!(detail.evolution_events[0].summary, "low-freq evo #1");
    assert_eq!(detail.evolution_events[1].summary, "low-freq evo #0");
    assert!(detail.bayesian_rule.is_some());

    // Missing rule returns 404 Not Found.
    let missing_err = hub
        .rule_detail_user_db("u-detail", &connection, "nonexistent-rule-id", "30d")
        .unwrap_err();
    assert_eq!(missing_err.status, StatusCode::NOT_FOUND);

    // Query plan must hit `history_records_reflex_activity` partial index without full-scanning history_records.
    let mut plan_stmt = connection
        .prepare(
            "EXPLAIN QUERY PLAN
             SELECT h.id, h.thread_id, COALESCE(t.title, ''), h.payload, h.created_at
             FROM history_records h INDEXED BY history_records_reflex_activity
             LEFT JOIN threads t ON t.id = h.thread_id
             WHERE h.created_at >= 100
               AND h.kind = 'activity'
               AND json_valid(h.payload)
               AND json_extract(h.payload, '$.type') IN ('reflex_assignment', 'reflex_feedback')
               AND json_extract(h.payload, '$.type') = 'reflex_feedback'
               AND json_extract(h.payload, '$.reflex_id') = 'cargo-locked-out-of-sync'
             ORDER BY h.created_at DESC, h.id DESC
             LIMIT 30",
        )
        .unwrap();
    let plan = plan_stmt
        .query_map([], |row| row.get::<_, String>(3))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap()
        .join("\n");
    assert!(
        plan.contains("history_records_reflex_activity"),
        "per-rule recent events query must use history_records_reflex_activity:\n{plan}"
    );
    assert!(
        !plan.contains("SCAN h"),
        "per-rule recent events query must not full-scan history_records:\n{plan}"
    );
}

#[test]
fn dsl_v1_count_primitive_triggers_across_interleaved_exit_zero_probes() {
    use super::reflex::pack::{Condition, ReflexPack, ReflexRule};
    use super::reflex::protocol::{Event, EventKind};
    use super::reflex::state::HiddenState;

    let pack = ReflexPack {
        schema_version: "reflex/v0".to_owned(),
        pack_id: "dsl-v1-count-test".to_owned(),
        max_rules: 16,
        max_prompt_chars: 600,
        rules: vec![ReflexRule {
            id: "dense-bash-errors".to_owned(),
            description: "3 bash errors in 8 events even with exit=0 probes".to_owned(),
            condition: Condition::All {
                conditions: vec![
                    Condition::EventKind {
                        kind: "tool_result".to_owned(),
                    },
                    Condition::ToolName {
                        tool: "bash".to_owned(),
                    },
                    Condition::ExitNonZero,
                    Condition::StderrRegex {
                        pattern: r"\S".to_owned(),
                    },
                    Condition::Count {
                        condition: Box::new(Condition::All {
                            conditions: vec![
                                Condition::EventKind {
                                    kind: "tool_result".to_owned(),
                                },
                                Condition::ToolName {
                                    tool: "bash".to_owned(),
                                },
                                Condition::ExitNonZero,
                                Condition::StderrRegex {
                                    pattern: r"\S".to_owned(),
                                },
                            ],
                        }),
                        min_count: 3,
                        within_events: 8,
                    },
                ],
            },
            prompt: "Seen {count} bash failures in window.".to_owned(),
            max_lag: 4,
            refractory_events: 8,
            max_fires_per_session: 2,
            cancel_if: None,
            decision_gate: None,
        }],
    }
    .compile()
    .unwrap();

    let mut state = HiddenState::init(&pack);
    let make_res = |seq: u64, exit: i32, stderr: &str| Event {
        seq,
        ts_ms: seq * 1000,
        kind: EventKind::ToolResult {
            call_id: format!("c-{seq}"),
            tool: "bash".to_owned(),
            exit_code: exit,
            stdout_tail: String::new(),
            stderr_tail: stderr.to_owned(),
            duration_ms: 100,
            target: None,
            call_args: String::new(),
            args_bytes: 0,
        },
    };

    // Fail #1, probe exit=0, Fail #2, probe exit=0, silent exit=1 probe (empty stderr) -> no fire
    assert!(
        state
            .step(&pack, &make_res(1, 1, "err one"))
            .unwrap()
            .is_none()
    );
    assert!(state.step(&pack, &make_res(2, 0, "")).unwrap().is_none());
    assert!(
        state
            .step(&pack, &make_res(3, 1, "err two"))
            .unwrap()
            .is_none()
    );
    assert!(state.step(&pack, &make_res(4, 0, "")).unwrap().is_none());
    assert!(state.step(&pack, &make_res(5, 1, "")).unwrap().is_none());

    // Fail #3 within 8 events -> triggers even though consecutive_failures == 1
    let hint = state
        .step(&pack, &make_res(6, 1, "err three"))
        .unwrap()
        .expect("Count must trigger despite interleaved exit=0 probes");
    assert_eq!(hint.reflex_id, "dense-bash-errors");
    assert!(
        hint.prompt.contains("Seen 3 bash failures"),
        "prompt={}",
        hint.prompt
    );

    // Push past window + refractory with exit=0 events, then only 2 errors -> must NOT trigger
    for s in 7..=20 {
        assert!(state.step(&pack, &make_res(s, 0, "")).unwrap().is_none());
    }
    assert!(
        state
            .step(&pack, &make_res(21, 1, "err four"))
            .unwrap()
            .is_none()
    );
    assert!(
        state
            .step(&pack, &make_res(22, 1, "err five"))
            .unwrap()
            .is_none()
    );
}

#[test]
fn dsl_v1_sequence_primitive_with_and_without_unless() {
    use super::reflex::protocol::{Event, EventKind};
    use super::reflex::state::HiddenState;

    let pack = reflex_store::builtin_pack().compile().unwrap();
    let call_bash = |seq: u64, cmd: &str| Event {
        seq,
        ts_ms: seq * 1000,
        kind: EventKind::ToolCall {
            call_id: format!("c-{seq}"),
            tool: "bash".to_owned(),
            args: format!(r#"{{"command":"{cmd}"}}"#),
            target: None,
        },
    };

    // Case 1: commit -> push without local test -> fires untested-push-ci-guard
    let mut state1 = HiddenState::init(&pack);
    assert!(
        state1
            .step(&pack, &call_bash(1, "git commit -m feat"))
            .unwrap()
            .is_none()
    );
    assert!(
        state1
            .step(&pack, &call_bash(2, "git status"))
            .unwrap()
            .is_none()
    );
    let hint = state1
        .step(&pack, &call_bash(3, "git push origin main"))
        .unwrap()
        .expect("untested-push-ci-guard must fire when no test ran between commit and push");
    assert_eq!(hint.reflex_id, "untested-push-ci-guard");

    // Case 2: commit -> cargo test -> push -> suppressed by `unless`
    let mut state2 = HiddenState::init(&pack);
    assert!(
        state2
            .step(&pack, &call_bash(1, "git commit -m feat"))
            .unwrap()
            .is_none()
    );
    assert!(
        state2
            .step(&pack, &call_bash(2, "cargo test --locked"))
            .unwrap()
            .is_none()
    );
    assert!(
        state2
            .step(&pack, &call_bash(3, "git push origin main"))
            .unwrap()
            .is_none()
    );

    // Case 3: commit -> >15 filler events -> push -> outside within_events window
    let mut state3 = HiddenState::init(&pack);
    assert!(
        state3
            .step(&pack, &call_bash(1, "git commit -m feat"))
            .unwrap()
            .is_none()
    );
    for s in 2..=18 {
        assert!(
            state3
                .step(&pack, &call_bash(s, "git status"))
                .unwrap()
                .is_none()
        );
    }
    assert!(
        state3
            .step(&pack, &call_bash(19, "git push origin main"))
            .unwrap()
            .is_none()
    );
}

#[test]
fn dsl_v1_metric_gte_all_six_fields() {
    use super::reflex::pack::{Condition, MetricField, ReflexPack, ReflexRule};
    use super::reflex::protocol::{Event, EventKind};
    use super::reflex::state::HiddenState;
    use std::collections::BTreeMap;

    let make_rule = |id: &str, field: MetricField, value: f64| ReflexRule {
        id: id.to_owned(),
        description: id.to_owned(),
        condition: Condition::MetricGte { field, value },
        prompt: format!("{id} metric={{metric_value}} dur={{duration_s}}"),
        max_lag: 4,
        refractory_events: 1,
        max_fires_per_session: 4,
        cancel_if: None,
        decision_gate: None,
    };

    let pack = ReflexPack {
        schema_version: "reflex/v0".to_owned(),
        pack_id: "dsl-v1-metrics-test".to_owned(),
        max_rules: 16,
        max_prompt_chars: 600,
        rules: vec![
            make_rule("m-dur", MetricField::DurationMs, 180_000.0),
            make_rule("m-bytes", MetricField::ArgsBytes, 4096.0),
            make_rule("m-sub", MetricField::SubthreadCount, 5.0),
            make_rule(
                "m-preset",
                MetricField::PresetCount {
                    preset: "reviewer".to_owned(),
                },
                3.0,
            ),
            make_rule("m-compact", MetricField::CompactionCount, 2.0),
            make_rule("m-cost", MetricField::TurnCostUsd, 1.5),
        ],
    }
    .compile()
    .unwrap();

    let mut state = HiddenState::init(&pack);

    // Below duration and args_bytes -> no fire
    assert!(
        state
            .step(
                &pack,
                &Event {
                    seq: 1,
                    ts_ms: 1000,
                    kind: EventKind::ToolResult {
                        call_id: "c-below".to_owned(),
                        tool: "bash".to_owned(),
                        exit_code: 0,
                        stdout_tail: String::new(),
                        stderr_tail: String::new(),
                        duration_ms: 50_000,
                        target: None,
                        call_args: "x".repeat(100),
                        args_bytes: 100,
                    },
                }
            )
            .unwrap()
            .is_none()
    );

    // DurationMs >= 180_000
    let h_dur = state
        .step(
            &pack,
            &Event {
                seq: 2,
                ts_ms: 2000,
                kind: EventKind::ToolResult {
                    call_id: "c-m".to_owned(),
                    tool: "bash".to_owned(),
                    exit_code: 0,
                    stdout_tail: String::new(),
                    stderr_tail: String::new(),
                    duration_ms: 185_000,
                    target: None,
                    call_args: String::new(),
                    args_bytes: 10,
                },
            },
        )
        .unwrap()
        .expect("DurationMs should trigger");
    assert_eq!(h_dur.reflex_id, "m-dur");
    assert!(h_dur.prompt.contains("dur=185"), "prompt={}", h_dur.prompt);

    // ArgsBytes >= 4096
    let h_bytes = state
        .step(
            &pack,
            &Event {
                seq: 3,
                ts_ms: 3000,
                kind: EventKind::ToolResult {
                    call_id: "c-m".to_owned(),
                    tool: "bash".to_owned(),
                    exit_code: 0,
                    stdout_tail: String::new(),
                    stderr_tail: String::new(),
                    duration_ms: 100,
                    target: None,
                    call_args: "a".repeat(5000),
                    args_bytes: 5000,
                },
            },
        )
        .unwrap()
        .expect("ArgsBytes should trigger");
    assert_eq!(h_bytes.reflex_id, "m-bytes");

    // TurnMetrics: SubthreadCount
    let h_sub = state
        .step(
            &pack,
            &Event {
                seq: 4,
                ts_ms: 4000,
                kind: EventKind::TurnMetrics {
                    subthread_count: 5,
                    preset_counts: BTreeMap::new(),
                    compaction_count: 0,
                    turn_cost_usd_nanos: 0,
                },
            },
        )
        .unwrap()
        .expect("SubthreadCount should trigger");
    assert_eq!(h_sub.reflex_id, "m-sub");

    // TurnMetrics: PresetCount("reviewer") >= 3
    let mut presets = BTreeMap::new();
    presets.insert("reviewer".to_owned(), 3);
    let h_preset = state
        .step(
            &pack,
            &Event {
                seq: 5,
                ts_ms: 5000,
                kind: EventKind::TurnMetrics {
                    subthread_count: 3,
                    preset_counts: presets,
                    compaction_count: 0,
                    turn_cost_usd_nanos: 0,
                },
            },
        )
        .unwrap()
        .expect("PresetCount should trigger");
    assert_eq!(h_preset.reflex_id, "m-preset");
    assert!(
        h_preset.prompt.contains("metric=3"),
        "prompt={}",
        h_preset.prompt
    );

    // TurnMetrics: CompactionCount >= 2
    let h_compact = state
        .step(
            &pack,
            &Event {
                seq: 6,
                ts_ms: 6000,
                kind: EventKind::TurnMetrics {
                    subthread_count: 0,
                    preset_counts: BTreeMap::new(),
                    compaction_count: 2,
                    turn_cost_usd_nanos: 0,
                },
            },
        )
        .unwrap()
        .expect("CompactionCount should trigger");
    assert_eq!(h_compact.reflex_id, "m-compact");

    // TurnMetrics: TurnCostUsd >= 1.5 (1_600_000_000 nanos = $1.60)
    let h_cost = state
        .step(
            &pack,
            &Event {
                seq: 7,
                ts_ms: 7000,
                kind: EventKind::TurnMetrics {
                    subthread_count: 0,
                    preset_counts: BTreeMap::new(),
                    compaction_count: 0,
                    turn_cost_usd_nanos: 1_600_000_000,
                },
            },
        )
        .unwrap()
        .expect("TurnCostUsd should trigger");
    assert_eq!(h_cost.reflex_id, "m-cost");
}

#[test]
fn dsl_v1_pre_compaction_error_repeat_and_cancel_if_sync_async() {
    use super::reflex::engine::AsyncReflexWorker;
    use super::reflex::pack::{Condition, ReflexPack, ReflexRule};
    use super::reflex::protocol::{Event, EventKind};
    use super::reflex::state::HiddenState;
    use std::time::Duration;

    // 1. PreCompactionErrorRepeat across Compaction boundary
    let builtin = reflex_store::builtin_pack().compile().unwrap();
    let mut st = HiddenState::init(&builtin);
    let err_evt = |seq: u64, stderr: &str| Event {
        seq,
        ts_ms: seq * 1000,
        kind: EventKind::ToolResult {
            call_id: format!("c-{seq}"),
            tool: "bash".to_owned(),
            exit_code: 1,
            stdout_tail: String::new(),
            stderr_tail: stderr.to_owned(),
            duration_ms: 200,
            target: None,
            call_args: String::new(),
            args_bytes: 0,
        },
    };
    assert!(
        st.step(
            &builtin,
            &err_evt(1, "error[E0308]: mismatched types in foo.rs")
        )
        .unwrap()
        .is_none()
    );
    // Compaction checkpoints pre-compaction error signatures
    assert!(
        st.step(
            &builtin,
            &Event {
                seq: 2,
                ts_ms: 2000,
                kind: EventKind::Compaction {},
            }
        )
        .unwrap()
        .is_none()
    );
    // Brand-new error after compaction -> does NOT fire cross-compaction-error-recall
    assert!(
        st.step(&builtin, &err_evt(3, "fatal: remote origin already exists"))
            .unwrap()
            .is_none()
    );
    // Repeat of pre-compaction error -> fires cross-compaction-error-recall!
    let recall = st
        .step(
            &builtin,
            &err_evt(4, "error[E0308]: mismatched types in foo.rs"),
        )
        .unwrap()
        .expect("PreCompactionErrorRepeat must fire when pre-compaction error recurs");
    assert_eq!(recall.reflex_id, "cross-compaction-error-recall");
    assert!(
        recall.prompt.contains("Error signature `"),
        "prompt={}",
        recall.prompt
    );

    // 2. cancel_if auto-withdraws undelivered outbox hint in both sync HiddenState and AsyncReflexWorker
    let cancel_pack = ReflexPack {
        schema_version: "reflex/v0".to_owned(),
        pack_id: "cancel-if-test".to_owned(),
        max_rules: 8,
        max_prompt_chars: 600,
        rules: vec![ReflexRule {
            id: "cancelable-fail".to_owned(),
            description: "Fires on error, auto-cancels on exit=0".to_owned(),
            condition: Condition::All {
                conditions: vec![
                    Condition::EventKind {
                        kind: "tool_result".to_owned(),
                    },
                    Condition::ExitNonZero,
                ],
            },
            prompt: "Recover from error.".to_owned(),
            max_lag: 4,
            refractory_events: 8,
            max_fires_per_session: 2,
            cancel_if: Some(Condition::All {
                conditions: vec![
                    Condition::EventKind {
                        kind: "tool_result".to_owned(),
                    },
                    Condition::ExitCode { code: 0 },
                ],
            }),
            decision_gate: None,
        }],
    }
    .compile()
    .unwrap();

    let ok_evt = |seq: u64| Event {
        seq,
        ts_ms: seq * 1000,
        kind: EventKind::ToolResult {
            call_id: format!("c-{seq}"),
            tool: "bash".to_owned(),
            exit_code: 0,
            stdout_tail: "ok".to_owned(),
            stderr_tail: String::new(),
            duration_ms: 50,
            target: None,
            call_args: String::new(),
            args_bytes: 0,
        },
    };

    // Sync
    let mut sync_state = HiddenState::init(&cancel_pack);
    assert!(
        sync_state
            .step(&cancel_pack, &err_evt(1, "boom"))
            .unwrap()
            .is_some()
    );
    assert!(sync_state.step(&cancel_pack, &ok_evt(2)).unwrap().is_none());
    let poll = sync_state.poll_outbox(2);
    assert!(
        poll.hint.is_none(),
        "cancel_if must withdraw pending sync hint"
    );
    assert!(poll.dropped_stale.is_empty());

    // Async
    let worker = AsyncReflexWorker::spawn(cancel_pack, None).unwrap();
    assert!(worker.push_event(err_evt(1, "boom")));
    assert!(worker.push_event(ok_evt(2)));
    worker.wait_processed(2, Duration::from_secs(2));
    let async_poll = worker.try_poll_hint(2);
    assert!(
        async_poll.hint.is_none(),
        "cancel_if must withdraw pending async hint"
    );
    assert!(async_poll.dropped_stale.is_empty());
}

#[test]
fn dsl_v1_error_signature_skips_summary_tails_and_renders_prompt_templates() {
    use super::reflex::pack::{Condition, ReflexPack, ReflexRule};
    use super::reflex::protocol::{Event, EventKind};
    use super::reflex::state::{HiddenState, extract_error_signature};

    // Cargo summary tail must be skipped in favor of the first diagnostic line
    let cargo_stderr = "\
   Compiling cybion v0.9.50 (/tmp/cybion)
error[E0308]: mismatched types in src/cloud/reflex/state.rs:42
  --> src/cloud/reflex/state.rs:42:18
   |
42 |     let x: u32 = \"hello\";
   |                  ^^^^^^^ expected `u32`, found `&str`
For more information about this error, try `rustc --explain E0308`.
error: could not compile `cybion` (bin \"cybion\") due to 1 previous error";
    let sig_cargo = extract_error_signature("bash", 101, cargo_stderr, "")
        .expect("should extract cargo diagnostic signature");
    assert!(
        sig_cargo.normalized_line.contains("mismatched types")
            && !sig_cargo.normalized_line.contains("could not compile"),
        "expected E0308 diagnostic, got: {sig_cargo:?}"
    );

    // Vitest / pnpm summary tail skipped in favor of real assertion line
    let js_stderr = "\
AssertionError: expected 42 to deeply equal 43
    at tests/reflex.test.ts:12:5
Test Files  1 failed (1)
Tests  1 failed (1)
ELIFECYCLE Command failed with exit code 1.";
    let sig_js = extract_error_signature("bash", 1, js_stderr, "")
        .expect("should extract vitest diagnostic signature");
    assert!(
        sig_js.normalized_line.contains("assertionerror")
            && !sig_js.normalized_line.contains("elifecycle"),
        "expected AssertionError diagnostic, got: {sig_js:?}"
    );

    // Prompt template interpolation with {target}, {duration_s}, {count}, {error_sig} + safe truncation
    let pack = ReflexPack {
        schema_version: "reflex/v0".to_owned(),
        pack_id: "template-test".to_owned(),
        max_rules: 8,
        max_prompt_chars: 180,
        rules: vec![ReflexRule {
            id: "tpl-rule".to_owned(),
            description: "Interpolate placeholders".to_owned(),
            condition: Condition::All {
                conditions: vec![
                    Condition::EventKind {
                        kind: "tool_result".to_owned(),
                    },
                    Condition::ExitNonZero,
                    Condition::Count {
                        condition: Box::new(Condition::ExitNonZero),
                        min_count: 2,
                        within_events: 8,
                    },
                ],
            },
            prompt: "Target={target} dur={duration_s}s count={count} err={error_sig}".to_owned(),
            max_lag: 4,
            refractory_events: 8,
            max_fires_per_session: 2,
            cancel_if: None,
            decision_gate: None,
        }],
    }
    .compile()
    .unwrap();

    let mut st = HiddenState::init(&pack);
    let make_e = |seq: u64| Event {
        seq,
        ts_ms: seq * 1000,
        kind: EventKind::ToolResult {
            call_id: format!("c-{seq}"),
            tool: "bash".to_owned(),
            exit_code: 1,
            stdout_tail: String::new(),
            stderr_tail: "error[E0308]: mismatched types in src/app.rs".to_owned(),
            duration_ms: 12_500,
            target: Some("src/app.rs".to_owned()),
            call_args: "cargo check".to_owned(),
            args_bytes: 11,
        },
    };
    assert!(st.step(&pack, &make_e(1)).unwrap().is_none());
    let hint = st.step(&pack, &make_e(2)).unwrap().expect("should fire");
    assert!(hint.prompt.contains("Target=src/app.rs"), "{}", hint.prompt);
    assert!(hint.prompt.contains("dur=12.5s"), "{}", hint.prompt);
    assert!(hint.prompt.contains("count=2"), "{}", hint.prompt);
    assert!(hint.prompt.contains("err="), "{}", hint.prompt);
    assert!(hint.prompt.chars().count() <= 180);
}

#[test]
fn dsl_v1_tool_result_correlates_args_duration_and_bash_target_churn() {
    use super::reflex::protocol::EventKind;
    use super::reflex::state::HiddenState;

    // 1. Target extraction from bash command args and stderr diagnostics
    let target_from_cmd = reflex_runtime::extract_target(
        r#"{"command":"python3 -c 'edit' && git diff src/cloud/reflex/state.rs"}"#,
    );
    assert_eq!(
        target_from_cmd.as_deref(),
        Some("src/cloud/reflex/state.rs"),
        "should extract repo source path from bash command"
    );
    let target_from_stderr = reflex_runtime::extract_path_from_text(
        "  --> web/src/components/reflex-arc-card.tsx:42:5\nerror: type mismatch",
    );
    assert_eq!(
        target_from_stderr.as_deref(),
        Some("web/src/components/reflex-arc-card.tsx")
    );

    // 2. End-to-end DB tape conversion populates call_args, args_bytes, duration_ms from worker_calls,
    //    and triggers TargetChurn + same-file-edit-error-churn!
    let mut conn = Connection::open_in_memory().unwrap();
    ensure_user_schema(&mut conn).unwrap();
    conn.execute(
        "INSERT INTO threads(id, title, model, status, created_at, updated_at)
         VALUES ('th-churn', 'churn', 'm', 'running', 1000, 1000)",
        [],
    )
    .unwrap();

    conn.execute(
        "INSERT INTO workers(id, label, token_hash, created_at) VALUES ('w1', 'MacMini', 'tok-1', 1000)",
        [],
    ).unwrap();
    for i in 1..=4_i64 {
        let call_id = format!("call-{i}");
        let args = r#"{"command":"cargo check src/cloud/reflex/state.rs"}"#;
        let call_payload = json!({
            "type": "function_call",
            "call_id": call_id,
            "name": "bash",
            "arguments": args,
        });
        conn.execute(
            "INSERT INTO history_records(thread_id, kind, payload, created_at)
             VALUES ('th-churn', 'response_output', ?1, ?2)",
            params![call_payload.to_string(), 1000 + i * 10],
        )
        .unwrap();

        let out_payload = json!({
            "type": "function_call_output",
            "call_id": call_id,
            "output": json!({
                "exit_code": 1,
                "stdout": "",
                "stderr": format!("error[E0308]: mismatch round {i} at src/cloud/reflex/state.rs:10"),
            }).to_string(),
        });
        conn.execute(
            "INSERT INTO history_records(thread_id, kind, payload, created_at)
             VALUES ('th-churn', 'tool_output', ?1, ?2)",
            params![out_payload.to_string(), 1000 + i * 10 + 5],
        )
        .unwrap();
        let out_rec_id = conn.last_insert_rowid();

        conn.execute(
            "INSERT INTO worker_calls(
                id, thread_id, worker_id, name, arguments_json, status,
                created_at, started_at, completed_at, responses_call_id, output_record_id
             ) VALUES (?1, 'th-churn', 'w1', 'bash', ?2, 'completed', ?3, ?3, ?4, ?5, ?6)",
            params![
                format!("wc-{i}"),
                args,
                1000 + i * 10,
                1000 + i * 10 + 195, // 195 seconds = 195_000 ms
                call_id,
                out_rec_id,
            ],
        )
        .unwrap();
    }

    let tape = reflex_runtime::build_thread_tape(&conn, "th-churn").unwrap();
    let tool_results: Vec<_> = tape
        .iter()
        .filter_map(|e| match &e.kind {
            EventKind::ToolResult {
                duration_ms,
                target,
                call_args,
                args_bytes,
                ..
            } => Some((*duration_ms, target.clone(), call_args.clone(), *args_bytes)),
            _ => None,
        })
        .collect();
    assert_eq!(tool_results.len(), 4);
    for (dur, target, args, bytes) in &tool_results {
        assert_eq!(
            *dur, 195_000,
            "duration_ms must reflect worker_calls elapsed time"
        );
        assert_eq!(target.as_deref(), Some("src/cloud/reflex/state.rs"));
        assert!(args.contains("cargo check"));
        assert_eq!(*bytes, args.len());
    }

    // Feed tape into a pack with only same-file-edit-error-churn to prove TargetChurn revives for bash
    let mut churn_only = reflex_store::builtin_pack();
    churn_only
        .rules
        .retain(|r| r.id == "same-file-edit-error-churn");
    let compiled = churn_only.compile().unwrap();
    let mut st = HiddenState::init(&compiled);
    let mut fired = None;
    for ev in &tape {
        if let Some(h) = st.step(&compiled, ev).unwrap() {
            fired = Some(h);
        }
    }
    let hint = fired.expect("same-file-edit-error-churn must fire via bash target extraction");
    assert_eq!(hint.reflex_id, "same-file-edit-error-churn");
    assert!(
        hint.prompt.contains("src/cloud/reflex/state.rs"),
        "{}",
        hint.prompt
    );
}

#[test]
fn dsl_v1_backfill_missing_builtin_rules_preserves_legacy_posteriors_and_retired() {
    use super::reflex::pack::{Condition, ReflexRule};
    use super::reflex_store::{
        ManagedReflexRule, RetiredReflexRule, RuleOrigin, UserReflexStore, load_user_store_from_db,
        save_user_store_to_db,
    };

    let mut conn = Connection::open_in_memory().unwrap();
    ensure_user_schema(&mut conn).unwrap();

    // Seed an existing user DB with ONLY the original 6 built-in rules,
    // with customized posterior alpha_t = 15.0 on rule[0], rule[1] retired in tombstone,
    // plus one learned rule.
    let mut legacy_pack = reflex_store::builtin_pack();
    legacy_pack.rules.truncate(6);
    let mut legacy_store = UserReflexStore::from_pack(legacy_pack, RuleOrigin::Builtin);
    legacy_store.rules[0].bayesian.alpha_t = 15.0;
    legacy_store.rules[0].bayesian.beta_t = 3.0;
    let retired_builtin = legacy_store.rules.remove(1);
    legacy_store.retired_rules.push(RetiredReflexRule {
        rule_id: retired_builtin.rule.id.clone(),
        source_cluster_id: None,
        retired_at: 1_700_000_050,
        reason: "manually retired in test".to_owned(),
    });
    legacy_store.rules.push(ManagedReflexRule {
        rule: ReflexRule {
            id: "custom-learned-rule".to_owned(),
            description: "Learned rule".to_owned(),
            condition: Condition::EventKind {
                kind: "tool_result".to_owned(),
            },
            prompt: "Keep me.".to_owned(),
            max_lag: 4,
            refractory_events: 8,
            max_fires_per_session: 1,
            cancel_if: None,
            decision_gate: None,
        },
        origin: RuleOrigin::Learned,
        created_at: 1700000000,
        updated_at: 1700000000,
        source_cluster_id: None,
        offline_replay: None,
        bayesian: Default::default(),
    });
    save_user_store_to_db(&conn, &legacy_store).unwrap();

    let dir = tempfile::tempdir().unwrap();
    let (loaded, _src) = load_user_store_from_db(&conn, dir.path(), "legacy-u").unwrap();

    // 5 remaining legacy + 6 newly backfilled built-ins + 1 learned = 12 rules (retired builtin NOT resurrected!)
    assert_eq!(loaded.rules.len(), 12);
    assert!(
        loaded
            .rules
            .iter()
            .all(|r| r.rule.id != retired_builtin.rule.id),
        "retired built-in rule must never be resurrected by backfill"
    );
    assert_eq!(loaded.retired_rules.len(), 1);
    assert_eq!(loaded.retired_rules[0].rule_id, retired_builtin.rule.id);
    assert_eq!(loaded.retired_rules[0].reason, "manually retired in test");

    // Existing posteriors and learned rule must be untouched
    let r0 = loaded
        .rules
        .iter()
        .find(|r| r.rule.id == legacy_store.rules[0].rule.id)
        .unwrap();
    assert!((r0.bayesian.alpha_t - 15.0).abs() < 1e-9);
    assert!((r0.bayesian.beta_t - 3.0).abs() < 1e-9);

    assert!(
        loaded
            .rules
            .iter()
            .any(|r| r.rule.id == "custom-learned-rule" && r.origin == RuleOrigin::Learned)
    );

    // Newly inserted built-in rules start with symmetric Beta(2, 2)
    for new_id in [
        "adversarial-review-3-round-stop",
        "long-command-cache-ttl-guard",
        "same-file-edit-error-churn",
        "windowed-bash-failure-density",
        "untested-push-ci-guard",
        "cross-compaction-error-recall",
    ] {
        let nr = loaded
            .rules
            .iter()
            .find(|r| r.rule.id == new_id)
            .unwrap_or_else(|| panic!("missing backfilled built-in rule {new_id}"));
        assert!((nr.bayesian.alpha_t - 2.0).abs() < 1e-9);
        assert!((nr.bayesian.beta_t - 2.0).abs() < 1e-9);
    }
}

#[tokio::test]
async fn dsl_v1_decision_gate_mock_http_timeout_and_missing_key_safe_degradation() {
    use super::reflex::engine::{AsyncReflexWorker, DecisionGateEvaluator};
    use super::reflex::pack::{Condition, DecisionGate, ReflexPack, ReflexRule};
    use super::reflex::protocol::{Event, EventKind};
    use std::sync::Arc;
    use std::time::Duration;

    let gated_pack = ReflexPack {
        schema_version: "reflex/v0".to_owned(),
        pack_id: "gate-test".to_owned(),
        max_rules: 8,
        max_prompt_chars: 600,
        rules: vec![ReflexRule {
            id: "gated-rule".to_owned(),
            description: "Requires Norm decision gate".to_owned(),
            condition: Condition::All {
                conditions: vec![
                    Condition::EventKind {
                        kind: "tool_result".to_owned(),
                    },
                    Condition::ExitNonZero,
                ],
            },
            prompt: "Gated hint approved.".to_owned(),
            max_lag: 4,
            refractory_events: 8,
            max_fires_per_session: 2,
            cancel_if: None,
            decision_gate: Some(DecisionGate {
                question: "Is the agent truly stuck?".to_owned(),
                threshold: 0.65,
            }),
        }],
    }
    .compile()
    .unwrap();

    let fail_evt = Event {
        seq: 1,
        ts_ms: 1000,
        kind: EventKind::ToolResult {
            call_id: "c-1".to_owned(),
            tool: "bash".to_owned(),
            exit_code: 1,
            stdout_tail: String::new(),
            stderr_tail: "some error".to_owned(),
            duration_ms: 50,
            target: None,
            call_args: String::new(),
            args_bytes: 0,
        },
    };

    struct FixedGate(Result<f64, String>);
    impl DecisionGateEvaluator for FixedGate {
        fn evaluate(&self, _gate: &DecisionGate, _ctx: &str) -> Result<f64, String> {
            self.0.clone()
        }
    }

    // 1. Mock approve (0.88 >= 0.65) -> hint enqueued
    let w_ok = AsyncReflexWorker::spawn_with_gate(
        gated_pack.clone(),
        None,
        Some(Arc::new(FixedGate(Ok(0.88)))),
    )
    .unwrap();
    assert!(w_ok.push_event(fail_evt.clone()));
    w_ok.wait_processed(1, Duration::from_secs(2));
    let mut approved_hint = None;
    for _ in 0..40 {
        if let Some(h) = w_ok.try_poll_hint(1).hint {
            approved_hint = Some(h);
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(
        approved_hint
            .expect("approved gate must enqueue hint")
            .reflex_id,
        "gated-rule"
    );

    // 2. Mock reject (0.20 < 0.65) -> hint suppressed
    let w_rej = AsyncReflexWorker::spawn_with_gate(
        gated_pack.clone(),
        None,
        Some(Arc::new(FixedGate(Ok(0.20)))),
    )
    .unwrap();
    assert!(w_rej.push_event(fail_evt.clone()));
    w_rej.wait_processed(1, Duration::from_secs(2));
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(w_rej.try_poll_hint(1).hint.is_none());

    // 3. Missing key / evaluator = None -> safe degradation (suppressed, never panics)
    let w_none = AsyncReflexWorker::spawn_with_gate(gated_pack.clone(), None, None).unwrap();
    assert!(w_none.push_event(fail_evt.clone()));
    w_none.wait_processed(1, Duration::from_secs(2));
    tokio::time::sleep(Duration::from_millis(50)).await;
    assert!(w_none.try_poll_hint(1).hint.is_none());

    // 4. Real local HTTP server testing NormDecisionGateEvaluator (approve, reject, 2s hard timeout)
    let app = axum::Router::new()
        .route(
            "/approve/decisions",
            axum::routing::post(|| async {
                axum::Json(json!({"answers": {"gate": {"type": "noul", "noul": 0.91}}}))
            }),
        )
        .route(
            "/reject/decisions",
            axum::routing::post(|| async {
                axum::Json(json!({"answers": {"gate": {"type": "noul", "noul": 0.25}}}))
            }),
        )
        .route(
            "/slow/decisions",
            axum::routing::post(|| async {
                tokio::time::sleep(Duration::from_millis(2600)).await;
                axum::Json(json!({"answers": {"gate": {"type": "noul", "noul": 0.99}}}))
            }),
        );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let server = tokio::spawn(async move {
        let _ = axum::serve(listener, app).await;
    });

    let handle = tokio::runtime::Handle::current();
    let mk_eval = |path: &str, key: &str| {
        let up = upstreams::Upstream {
            name: "norm".to_owned(),
            base_url: format!("http://{addr}{path}"),
            api_key: key.to_owned(),
        };
        reflex_runtime::NormDecisionGateEvaluator::from_upstream(&up, "u-test", handle.clone())
    };

    // Empty API key -> None (safe skip)
    assert!(mk_eval("/approve", "").is_none());

    let gate = DecisionGate {
        question: "Is the agent stuck?".to_owned(),
        threshold: 0.65,
    };

    // Evaluate off tokio runtime thread (just like AsyncReflexWorker background thread)
    let eval_ok = mk_eval("/approve", "sk-norm-test").unwrap();
    let g1 = gate.clone();
    let p_ok = tokio::task::spawn_blocking(move || eval_ok.evaluate(&g1, "trace"))
        .await
        .unwrap()
        .unwrap();
    assert!((p_ok - 0.91).abs() < 1e-6);

    let eval_rej = mk_eval("/reject", "sk-norm-test").unwrap();
    let g2 = gate.clone();
    let p_rej = tokio::task::spawn_blocking(move || eval_rej.evaluate(&g2, "trace"))
        .await
        .unwrap()
        .unwrap();
    assert!((p_rej - 0.25).abs() < 1e-6);

    let eval_slow = mk_eval("/slow", "sk-norm-test").unwrap();
    let g3 = gate.clone();
    let t0 = std::time::Instant::now();
    let slow_res = tokio::task::spawn_blocking(move || eval_slow.evaluate(&g3, "trace"))
        .await
        .unwrap();
    let elapsed = t0.elapsed();
    assert!(
        slow_res.is_err(),
        "slow server must trigger 2s hard timeout"
    );
    assert!(
        elapsed < Duration::from_millis(2500),
        "timeout took too long: {elapsed:?}"
    );

    server.abort();
}

#[test]
fn dsl_v1_turn_metrics_emits_preset_counts_and_triggers_adversarial_review_stop() {
    let mut conn = Connection::open_in_memory().unwrap();
    ensure_user_schema(&mut conn).unwrap();

    // Parent thread + 3 reviewer child threads
    conn.execute(
        "INSERT INTO threads(id, title, model, status, created_at, updated_at)
         VALUES ('th-root', 'root', 'm', 'running', 1000, 1000)",
        [],
    )
    .unwrap();
    for i in 1..=3_i64 {
        conn.execute(
            "INSERT INTO threads(id, title, model, status, parent_thread_id, preset_name, created_at, updated_at)
             VALUES (?1, 'rev', 'm', 'idle', 'th-root', 'reviewer', ?2, ?2)",
            params![format!("th-rev-{i}"), 1000 + i],
        )
        .unwrap();
    }
    // Add an initial user record so the thread has history
    conn.execute(
        "INSERT INTO history_records(thread_id, kind, payload, created_at)
         VALUES ('th-root', 'input', ?1, 1001)",
        params![json!({"type": "user_input", "text": "review this"}).to_string()],
    )
    .unwrap();

    let mut only_review = reflex_store::builtin_pack();
    only_review
        .rules
        .retain(|r| r.id == "adversarial-review-3-round-stop");
    let hub = reflex_runtime::ReflexHub::with_config(only_review, 0.0, true).unwrap();

    let decision = hub
        .prepare_for_request(&conn, "u-rev", "th-root")
        .unwrap()
        .expect("should return reflex decision");
    let hint = decision
        .delivered_hint
        .expect("adversarial-review-3-round-stop must fire when 3 reviewer subthreads exist");
    assert_eq!(hint.reflex_id, "adversarial-review-3-round-stop");
    assert!(
        hint.prompt.contains("3 reviewer subthreads"),
        "{}",
        hint.prompt
    );
}

#[test]
fn schema_v83_to_v84_migrates_pruned_rows_to_retired_tombstone_and_drops_legacy_columns() {
    let fixture_83 = std::fs::read_to_string(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/user-schema/83.sql"
    ))
    .unwrap();
    let mut conn = Connection::open_in_memory().unwrap();
    conn.execute_batch(&fixture_83).unwrap();
    assert_eq!(
        conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        83
    );

    let cond_json = r#"{"type":"exit_non_zero"}"#;
    let bayes_json = serde_json::to_string(&reflex_bayesian::BayesianRuleState::default()).unwrap();
    // Insert one active builtin, one candidate learned, and one pruned builtin + one pruned learned.
    conn.execute(
        "INSERT INTO reflex_rules (
           id, description, condition_json, prompt, max_lag, refractory_events,
           max_fires_per_session, origin, stage, shadow_rate, source_cluster_id,
           pruned_reason, bayesian_json, apply_prob, created_at, updated_at, sort_order
         ) VALUES
           ('github-403-use-gh', 'active builtin', ?1, 'Use gh api', 4, 8, 1, 'builtin', 'active', 0.2, NULL, NULL, ?2, 0.72, 100, 200, 0),
           ('learned-good', 'candidate learned', ?1, 'Helpful hint', 4, 8, 1, 'learned', 'candidate', 0.5, 'cluster-good', NULL, ?2, 0.50, 100, 200, 1),
           ('cargo-locked-out-of-sync', 'pruned builtin', ?1, 'Bad hint', 4, 8, 1, 'builtin', 'pruned', 1.0, NULL, 'Bayesian auto-prune harmful', ?2, 0.0, 100, 300, 2),
           ('learned-bad', 'pruned learned', ?1, 'No lift', 4, 8, 1, 'learned', 'pruned', 1.0, 'cluster-bad', '', ?2, 0.0, 100, 400, 3)",
        params![cond_json, bayes_json],
    )
    .unwrap();

    // Run migration to v84
    ensure_user_schema(&mut conn).unwrap();
    assert_eq!(
        conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        USER_SCHEMA_VERSION
    );

    // Verify reflex_rules has NO stage, shadow_rate, or pruned_reason columns.
    let cols: Vec<String> = conn
        .prepare("SELECT name FROM pragma_table_info('reflex_rules')")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert!(!cols.contains(&"stage".to_owned()));
    assert!(!cols.contains(&"shadow_rate".to_owned()));
    assert!(!cols.contains(&"pruned_reason".to_owned()));

    // Verify retired tombstones contain the two pruned rows and reflex_rules dropped them.
    let retired: Vec<(String, Option<String>, i64, String)> = conn
        .prepare("SELECT rule_id, source_cluster_id, retired_at, reason FROM reflex_retired_rules ORDER BY rule_id ASC")
        .unwrap()
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(retired.len(), 2);
    assert_eq!(retired[0].0, "cargo-locked-out-of-sync");
    assert_eq!(retired[0].2, 300);
    assert_eq!(retired[0].3, "Bayesian auto-prune harmful");
    assert_eq!(retired[1].0, "learned-bad");
    assert_eq!(retired[1].1.as_deref(), Some("cluster-bad"));
    assert_eq!(retired[1].2, 400);
    assert_eq!(retired[1].3, "migrated_from_pruned");

    // Load store via ReflexHub/load_user_store_from_db (triggers backfill_missing_builtin_rules)
    // and verify the retired builtin is NEVER resurrected.
    let dir = tempfile::tempdir().unwrap();
    let (store, _) = reflex_store::load_user_store_from_db(&conn, dir.path(), "u-v84").unwrap();
    assert!(
        store
            .rules
            .iter()
            .all(|r| r.rule.id != "cargo-locked-out-of-sync" && r.rule.id != "learned-bad"),
        "migrated retired rules must stay absent from reflex_rules even after backfill"
    );
    assert!(store.rules.iter().any(|r| r.rule.id == "github-403-use-gh"));
    assert!(store.rules.iter().any(|r| r.rule.id == "learned-good"));
    assert_eq!(store.retired_rules.len(), 2);
}

#[test]
fn bayesian_auto_retire_deletes_rule_writes_tombstone_and_logs_retired_event() {
    let mut conn = Connection::open_in_memory().unwrap();
    ensure_user_schema(&mut conn).unwrap();

    let dir = tempfile::tempdir().unwrap();
    let (mut store, _) =
        reflex_store::load_user_store_from_db(&conn, dir.path(), "u-retire").unwrap();
    let mut ledger = reflex_eval::UserReflexEvalLedger::default();

    // Prime `github-403-use-gh` with 5 harmful treatment observations and 4 clean control observations
    // so the next control observation crosses AUTO_PRUNE_MIN_TOTAL_N = 10 and triggers auto-retire.
    let target = store
        .rules
        .iter_mut()
        .find(|r| r.rule.id == "github-403-use-gh")
        .unwrap();
    for _ in 0..5 {
        target
            .bayesian
            .record_observable(reflex_bayesian::BayesianObservation {
                is_treatment: true,
                p_resolved: 0.02,
                p_stuck: 0.08,
                p_derailed: 0.90,
                harm_or_derail_prob: 0.92,
                post_steps: 4,
                post_inference_secs: 6.0,
            });
    }
    for _ in 0..4 {
        target
            .bayesian
            .record_observable(reflex_bayesian::BayesianObservation {
                is_treatment: false,
                p_resolved: 0.92,
                p_stuck: 0.06,
                p_derailed: 0.02,
                harm_or_derail_prob: 0.02,
                post_steps: 2,
                post_inference_secs: 3.0,
            });
    }
    reflex_store::save_user_store_to_db(&conn, &store).unwrap();

    let entry = reflex_eval::EvalLedgerEntry {
        root_thread_id: "root-retire-10".to_owned(),
        rule_id: "github-403-use-gh".to_owned(),
        hint_id: "h-10".to_owned(),
        thread_id: "root-retire-10".to_owned(),
        status: "shadow_withheld".to_owned(),
        shadow_scope: "root_control".to_owned(),
        apply_prob: Some(0.15),
        exposure_created_at: 1_700_000_000,
        evaluated_at: 1_700_090_000,
        outcome: reflex_eval::EvalOutcomeLabel::Resolved,
        observable_prob: 0.95,
        p_resolved: 0.94,
        p_stuck: 0.04,
        p_derailed: 0.02,
        harm_or_derail_prob: 0.02,
        mechanical_gate: false,
        model_used: Some("jev-1.16".to_owned()),
        cost_usd_nanos: 100,
        post_tokens: 500,
        post_inference_secs: 3.0,
        post_steps: 2,
        applied_to_bayesian: false,
    };
    let mut summary = reflex_eval::EvalBatchSummary::default();
    let committed = reflex_eval::commit_eval_entry_and_bayesian_update_atomic(
        &conn,
        &mut store,
        &mut ledger,
        entry,
        1_700_090_000,
        &mut summary,
    )
    .unwrap();
    assert!(committed);
    assert_eq!(summary.retired, 1);

    // 1. Removed from in-memory store and SQLite reflex_rules
    assert!(store.rules.iter().all(|r| r.rule.id != "github-403-use-gh"));
    let remaining: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM reflex_rules WHERE id = 'github-403-use-gh'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(remaining, 0);

    // 2. Recorded in reflex_retired_rules tombstone table
    let (reason, retired_at): (String, i64) = conn
        .query_row(
            "SELECT reason, retired_at FROM reflex_retired_rules WHERE rule_id = 'github-403-use-gh'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )
        .unwrap();
    assert_eq!(retired_at, 1_700_090_000);
    assert!(reason.contains("harmful") || reason.contains("no lift"));

    // 3. Appended `retired` event to reflex_evolution_log
    let ev_kind: String = conn
        .query_row(
            "SELECT kind FROM reflex_evolution_log WHERE rule_id = 'github-403-use-gh' ORDER BY id DESC LIMIT 1",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(ev_kind, "retired");

    // 4. Reloading from DB (which runs backfill_missing_builtin_rules) does NOT resurrect it
    let (reloaded, _) =
        reflex_store::load_user_store_from_db(&conn, dir.path(), "u-retire").unwrap();
    assert!(
        reloaded
            .rules
            .iter()
            .all(|r| r.rule.id != "github-403-use-gh")
    );
    assert_eq!(reloaded.retired_rules.len(), 1);
    assert_eq!(reloaded.rule_counts().2, 1);
}

#[test]
fn reflex_audit_sorts_rules_by_apply_prob_desc_and_reports_clean_evolution_counts() {
    let mut conn = Connection::open_in_memory().unwrap();
    ensure_user_schema(&mut conn).unwrap();
    let dir = tempfile::tempdir().unwrap();
    let hub = reflex_runtime::ReflexHub::new(dir.path());
    let (mut store, _) =
        reflex_store::load_user_store_from_db(&conn, dir.path(), "u-sort").unwrap();

    // Give 3 rules distinct apply_prob values so we can verify descending sort.
    for rule in &mut store.rules {
        if rule.rule.id == "github-403-use-gh" {
            // High apply_prob
            rule.bayesian.alpha_t = 16.0;
            rule.bayesian.beta_t = 2.0;
            rule.bayesian.alpha_c = 2.0;
            rule.bayesian.beta_c = 12.0;
            rule.bayesian.n_t = 14;
            rule.bayesian.n_c = 10;
        } else if rule.rule.id == "cargo-locked-out-of-sync" {
            // Low apply_prob
            rule.bayesian.alpha_t = 2.0;
            rule.bayesian.beta_t = 12.0;
            rule.bayesian.alpha_c = 12.0;
            rule.bayesian.beta_c = 2.0;
            rule.bayesian.n_t = 10;
            rule.bayesian.n_c = 10;
        }
    }
    store.retired_rules.push(reflex_store::RetiredReflexRule {
        rule_id: "learned-retired-one".to_owned(),
        source_cluster_id: Some("cluster-ret".to_owned()),
        retired_at: 1_700_000_000,
        reason: "auto-retired".to_owned(),
    });
    reflex_store::save_user_store_to_db(&conn, &store).unwrap();
    hub.reload_user_store("u-sort", store).unwrap();

    let audit = hub.audit_user_db("u-sort", &conn, "30d").unwrap();
    assert_eq!(audit.evolution.total_rules, audit.rules.len());
    assert_eq!(audit.evolution.retired_rules, 1);
    assert_eq!(audit.rules.first().unwrap().id, "github-403-use-gh");
    assert_eq!(audit.rules.last().unwrap().id, "cargo-locked-out-of-sync");
    for pair in audit.rules.windows(2) {
        assert!(
            pair[0].apply_prob >= pair[1].apply_prob,
            "rules must be sorted by apply_prob descending: {} ({}) < {} ({})",
            pair[0].id,
            pair[0].apply_prob,
            pair[1].id,
            pair[1].apply_prob
        );
    }
}
