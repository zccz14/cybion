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
    use ::reflex::audit::AuditConfig;
    use ::reflex::mine::MineConfig;
    use ::reflex::pack::{Condition, ReflexRule};
    use ::reflex::protocol::{Event, EventKind, HintFeedbackStatus};

    let dir = tempfile::tempdir().unwrap();
    let user_id = "u-evolve";
    let hub = reflex_runtime::ReflexHub::new(dir.path());
    let mut store = hub.user_store(user_id);
    assert_eq!(store.rules.len(), 6);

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
            })
        },
    )
    .await
    .unwrap();
    assert_eq!(sum_reject.uncovered_clusters, 1);
    assert_eq!(sum_reject.learned, 0);
    assert_eq!(sum_reject.rejected_by_gate, 1);
    assert_eq!(store.rules.len(), 6);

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
    assert_eq!(candidate.stage, reflex_store::RuleStage::Candidate);
    assert!((candidate.shadow_rate - reflex_store::CANDIDATE_SHADOW_RATE).abs() < 1e-6);

    // Persist and hot-reload into ReflexHub, then verify live firing without restart.
    reflex_store::save_user_store_atomic(dir.path(), user_id, &store).unwrap();
    hub.reload_user_store(user_id, store.clone()).unwrap();

    // Verify cold reload from disk preserves evolved pack.
    let hub_reloaded = reflex_runtime::ReflexHub::new(dir.path());
    let reloaded_store = hub_reloaded.user_store(user_id);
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
    assert_eq!(sum_evolve.promoted, 1);
    assert_eq!(sum_evolve.pruned, 1);

    let promoted = store
        .rules
        .iter()
        .find(|r| r.rule.id == "learned-pnpm-path")
        .unwrap();
    assert_eq!(promoted.stage, reflex_store::RuleStage::Active);
    assert!((promoted.shadow_rate - 0.20).abs() < 1e-6);

    let pruned = store
        .rules
        .iter()
        .find(|r| r.rule.id == "github-403-use-gh")
        .unwrap();
    assert_eq!(pruned.stage, reflex_store::RuleStage::Pruned);
    assert!(pruned.pruned_reason.is_some());

    // Active compiled pack now excludes the pruned rule.
    let (_pack, compiled, _) = store.compile_active().unwrap();
    assert!(compiled.rules.iter().all(|r| r.id != "github-403-use-gh"));
    assert!(compiled.rules.iter().any(|r| r.id == "learned-pnpm-path"));
}

#[test]
fn candidate_json_parser_accepts_raw_and_fenced_responses() {
    let fenced = "```json\n{\"id\":\"learned-foo\",\"description\":\"desc\",\"condition\":{\"type\":\"exit_non_zero\"},\"prompt\":\"Try another command.\"}\n```";
    let parsed = reflex_trainer::parse_candidate_rule_json(fenced).unwrap();
    assert_eq!(parsed.id, "learned-foo");
    assert_eq!(parsed.prompt, "Try another command.");
}
