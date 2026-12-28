use super::audit::{AuditConfig, audit_tapes};
use super::engine::AsyncReflexWorker;
use super::mine::{CandidateGate, MineConfig, mine_tapes, verify_candidate_rule};
use super::pack::{Condition, ReflexPack, ReflexRule};
use super::protocol::{
    Event, EventKind, Hint, HintFeedbackStatus, PROTOCOL_VERSION, should_shadow_withhold_session,
};
use super::state::HiddenState;
use std::collections::BTreeMap;
use std::time::Duration;

fn sample_rule(id: &str, pattern: &str) -> ReflexRule {
    ReflexRule {
        id: id.to_owned(),
        description: "sample rule".to_owned(),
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
                    pattern: pattern.to_owned(),
                },
            ],
        },
        prompt: "Switch approach immediately.".to_owned(),
        max_lag: 4,
        refractory_events: 4,
        max_fires_per_session: 1,
        cancel_if: None,
        decision_gate: None,
    }
}

fn sample_pack(rules: Vec<ReflexRule>) -> ReflexPack {
    ReflexPack {
        schema_version: PROTOCOL_VERSION.to_owned(),
        pack_id: "embedded-test-pack".to_owned(),
        max_rules: 32,
        max_prompt_chars: 400,
        rules,
    }
}

#[test]
fn protocol_freshness_and_deterministic_shadow_session_hash() {
    let hint = Hint {
        hint_id: "h1".to_owned(),
        reflex_id: "r1".to_owned(),
        based_on_seq: 10,
        max_lag: 4,
        prompt: "p".to_owned(),
    };
    assert!(hint.is_fresh_at(10));
    assert!(hint.is_fresh_at(14));
    assert!(!hint.is_fresh_at(15));

    assert!(!should_shadow_withhold_session("u:root", 0.0));
    assert!(should_shadow_withhold_session("u:root", 1.0));
    let a = should_shadow_withhold_session("u:root-42", 0.2);
    let b = should_shadow_withhold_session("u:root-42", 0.2);
    assert_eq!(a, b);
}

#[test]
fn pack_compile_rejects_invalid_regex_and_duplicate_ids() {
    let bad_regex = sample_pack(vec![sample_rule("r1", "[unclosed")]);
    assert!(bad_regex.compile().is_err());

    let dup = sample_pack(vec![sample_rule("r1", "err"), sample_rule("r1", "other")]);
    assert!(dup.compile().is_err());
}

#[test]
fn state_stepping_respects_max_fires_and_session_reset() {
    let compiled = sample_pack(vec![sample_rule("r-boom", "boom")])
        .compile()
        .unwrap();
    let mut state = HiddenState::init(&compiled);

    let err_ev = |seq: u64| Event {
        seq,
        ts_ms: seq * 10,
        kind: EventKind::ToolResult {
            call_id: format!("c{seq}"),
            tool: "bash".to_owned(),
            exit_code: 1,
            stdout_tail: String::new(),
            stderr_tail: "fatal boom".to_owned(),
            duration_ms: 5,
            target: None,
            call_args: String::new(),
            args_bytes: 0,
        },
    };

    let h1 = state
        .step(&compiled, &err_ev(1))
        .unwrap()
        .expect("fires first");
    assert_eq!(h1.reflex_id, "r-boom");
    let _ = state
        .step(
            &compiled,
            &Event {
                seq: 2,
                ts_ms: 20,
                kind: EventKind::HintFeedback {
                    hint_id: h1.hint_id,
                    reflex_id: h1.reflex_id,
                    status: HintFeedbackStatus::Delivered,
                },
            },
        )
        .unwrap();
    // Same session: max_fires_per_session = 1 suppresses second fire.
    assert!(state.step(&compiled, &err_ev(10)).unwrap().is_none());

    // New SessionStart resets per-session fire budget.
    let _ = state
        .step(
            &compiled,
            &Event {
                seq: 11,
                ts_ms: 110,
                kind: EventKind::SessionStart {
                    goal: String::new(),
                    cwd: String::new(),
                    meta: BTreeMap::new(),
                },
            },
        )
        .unwrap();
    let h2 = state
        .step(&compiled, &err_ev(12))
        .unwrap()
        .expect("fires in new epoch");
    assert_eq!(h2.reflex_id, "r-boom");
}

#[test]
fn async_worker_non_blocking_push_poll_and_stale_drop() {
    let compiled = sample_pack(vec![sample_rule("r-boom", "boom")])
        .compile()
        .unwrap();
    let worker = AsyncReflexWorker::spawn(compiled, None).unwrap();
    assert!(worker.push_event(Event {
        seq: 1,
        ts_ms: 10,
        kind: EventKind::ToolResult {
            call_id: "c1".to_owned(),
            tool: "bash".to_owned(),
            exit_code: 1,
            stdout_tail: String::new(),
            stderr_tail: "fatal boom".to_owned(),
            duration_ms: 1,
            target: None,
            call_args: String::new(),
            args_bytes: 0,
        },
    }));
    let mut polled = None;
    for _ in 0..50 {
        let res = worker.try_poll_hint(2);
        if res.hint.is_some() {
            polled = res.hint;
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let hint = polled.expect("worker emits hint asynchronously");
    assert_eq!(hint.reflex_id, "r-boom");
    assert!(worker.ack_feedback(3, 30, &hint, HintFeedbackStatus::Delivered));
}

#[test]
fn mine_tapes_candidate_gate_and_audit_tapes_end_to_end() {
    let empty_pack = sample_pack(vec![]).compile().unwrap();
    let mut tapes = Vec::new();
    for t in 0..3u64 {
        tapes.push(vec![
            Event {
                seq: 1,
                ts_ms: 10 + t,
                kind: EventKind::ToolResult {
                    call_id: "c1".to_owned(),
                    tool: "bash".to_owned(),
                    exit_code: 127,
                    stdout_tail: String::new(),
                    stderr_tail: "zsh: command not found: foobar".to_owned(),
                    duration_ms: 5,
                    target: None,
                    call_args: String::new(),
                    args_bytes: 0,
                },
            },
            Event {
                seq: 2,
                ts_ms: 20 + t,
                kind: EventKind::ToolResult {
                    call_id: "c2".to_owned(),
                    tool: "bash".to_owned(),
                    exit_code: 127,
                    stdout_tail: String::new(),
                    stderr_tail: "zsh: command not found: foobar".to_owned(),
                    duration_ms: 5,
                    target: None,
                    call_args: String::new(),
                    args_bytes: 0,
                },
            },
        ]);
    }
    let mine = mine_tapes(&empty_pack, &tapes, &MineConfig::default()).unwrap();
    assert_eq!(mine.clusters.len(), 1);
    let candidate = sample_rule("r-foobar", "command not found: foobar");
    let verified = verify_candidate_rule(
        &empty_pack,
        &candidate,
        &tapes,
        &mine.clusters[0].error_sig,
        &CandidateGate::default(),
    )
    .unwrap();
    assert!(verified.gate_passed);

    let compiled_with_rule = sample_pack(vec![candidate]).compile().unwrap();
    let audit = audit_tapes(&compiled_with_rule, &tapes, &AuditConfig::default()).unwrap();
    assert_eq!(audit.tapes_analyzed, 3);
}
