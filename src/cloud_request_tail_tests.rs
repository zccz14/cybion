use super::*;

fn tail_connection() -> Connection {
    let mut connection = Connection::open_in_memory().unwrap();
    ensure_user_schema(&mut connection).unwrap();
    connection
        .execute(
            "INSERT INTO threads(id,title,model,status,created_at,updated_at) VALUES('th','T','model','idle',1,1)",
            [],
        )
        .unwrap();
    connection
}

fn record_at(connection: &Connection, kind: &str, payload: Value, created_at: i64) -> i64 {
    persist_history_record(
        connection,
        HistoryRecordInsert {
            thread_id: "th",
            kind,
            payload: &payload,
            created_at,
        },
    )
    .unwrap()
}

fn record(connection: &Connection, kind: &str, payload: Value) -> i64 {
    record_at(connection, kind, payload, now())
}

/// One finished inference request, stamped where the caller wants it.
fn audit_at(connection: &Connection, started_at: i64, seconds: i64, input: i64) -> i64 {
    connection
        .execute(
            "INSERT INTO reasoning_audits(thread_id,request_kind,model,status,started_at,
                                          finished_at,input_tokens,output_tokens,cached_tokens)
             VALUES('th','inference','model','completed',?,?,?,100,0)",
            params![started_at, started_at + seconds, input],
        )
        .unwrap();
    connection.last_insert_rowid()
}

fn note(connection: &Connection, id: &str, text: &str) {
    connection
        .execute(
            "INSERT INTO notes(id,thread_id,text,created_at) VALUES(?,'th',?,1)",
            params![id, text],
        )
        .unwrap();
}

fn audit(connection: &Connection, input: i64, output: i64, cached: i64) -> i64 {
    connection
        .execute(
            "INSERT INTO reasoning_audits(thread_id,request_kind,model,status,started_at,
                                          input_tokens,output_tokens,cached_tokens)
             VALUES('th','inference','model','completed',1,?,?,?)",
            params![input, output, cached],
        )
        .unwrap();
    connection.last_insert_rowid()
}

/// The tail message a compiled request ends with.
fn tail_text(items: &[Value]) -> String {
    items
        .last()
        .and_then(|item| item["content"].as_str())
        .unwrap_or_default()
        .to_owned()
}

/// The tail messages that carry a notes block.
fn notes_lines(items: &[Value]) -> Vec<String> {
    items
        .iter()
        .filter_map(|item| item.get("content").and_then(Value::as_str))
        .filter(|content| content.starts_with("Sticky notes"))
        .map(str::to_owned)
        .collect()
}

#[test]
fn a_frozen_tail_replays_as_the_last_item_the_model_reads() {
    let connection = tail_connection();
    let directory = tempfile::tempdir().unwrap();
    record(&connection, "input", json!({"role":"user","content":"go"}));
    note(&connection, "n1", "完成交付");
    let tail = request_tail::append(&connection, "th", None)
        .unwrap()
        .unwrap();
    let compiled = compile_thread_context(&connection, directory.path(), "th", tail).unwrap();
    assert_eq!(compiled.idx_tail, tail);
    let last = compiled.items.last().unwrap();
    assert_eq!(last["role"], "user");
    let text = last["content"].as_str().unwrap();
    assert!(text.contains("完成交付"), "{text}");
    assert!(text.contains("[spend]"), "{text}");
    assert_eq!(notes_lines(&compiled.items).len(), 1);
}

#[test]
fn compiling_the_same_range_twice_reproduces_the_same_items() {
    let connection = tail_connection();
    let directory = tempfile::tempdir().unwrap();
    record(&connection, "input", json!({"role":"user","content":"go"}));
    note(&connection, "n1", "完成交付");
    audit(&connection, 1_000, 200, 800);
    let tail = request_tail::append(&connection, "th", None)
        .unwrap()
        .unwrap();
    let first = compile_thread_context(&connection, directory.path(), "th", tail).unwrap();
    let second = compile_thread_context(&connection, directory.path(), "th", tail).unwrap();
    assert_eq!(first.items, second.items);
    assert_eq!(first.idx_head, second.idx_head);
}

#[test]
fn delivered_tails_stay_append_only_while_orphan_and_legacy_tails_never_replay() {
    let connection = tail_connection();
    let directory = tempfile::tempdir().unwrap();
    record(&connection, "input", json!({"role":"user","content":"go"}));

    // A legacy pre-role (`developer`) tail before an assistant output must
    // never re-enter historical replay and bust single-system-slot caches.
    record(
        &connection,
        "activity",
        json!({"type":"request_tail","text":"[spend] legacy developer tail","spend":null}),
    );
    record(
        &connection,
        "response_output",
        json!({"type":"message","role":"assistant","content":[{"type":"output_text","text":"legacy"}]}),
    );

    // An orphan tail from an aborted turn followed directly by a new user input
    // (no assistant response) stays evidence only.
    record(
        &connection,
        "input",
        json!({"role":"user","content":"aborted"}),
    );
    note(&connection, "n1", "完成交付");
    let _aborted = request_tail::append(&connection, "th", None)
        .unwrap()
        .unwrap();

    // New user input + a failed attempt tail superseded by a successful retry
    // tail: only the final delivered tail before `response_output` replays.
    record(
        &connection,
        "input",
        json!({"role":"user","content":"retry"}),
    );
    let _failed_attempt = request_tail::append(&connection, "th", None)
        .unwrap()
        .unwrap();
    let delivered = request_tail::append(&connection, "th", None)
        .unwrap()
        .unwrap();
    let turn_1 = compile_thread_context(&connection, directory.path(), "th", delivered).unwrap();

    let answer = record(
        &connection,
        "response_output",
        json!({"type":"message","role":"assistant","content":[{"type":"output_text","text":"done"}]}),
    );
    note(&connection, "n2", "再检查一遍");
    let tail_2 = request_tail::append(&connection, "th", None)
        .unwrap()
        .unwrap();
    assert!(delivered < answer && answer < tail_2);

    let turn_2 = compile_thread_context(&connection, directory.path(), "th", tail_2).unwrap();
    // Turn 2 must keep Turn 1's compiled prefix byte-for-byte intact so
    // end-of-message prompt caches hit on every step.
    assert_eq!(&turn_2.items[..turn_1.items.len()], &turn_1.items[..]);
    assert!(
        !turn_2
            .items
            .iter()
            .any(|item| item["content"].as_str() == Some("[spend] legacy developer tail")),
        "legacy developer tail must not replay in history"
    );
    // Delivered turn-1 tail + turn-2 tail (after note n2 was added) both carry
    // full notes blocks, while aborted & failed-retry orphan tails were dropped.
    let replayed = notes_lines(&turn_2.items);
    assert_eq!(replayed.len(), 2);
    assert!(replayed[0].contains("完成交付"));
    assert!(!replayed[0].contains("再检查一遍"));
    assert!(replayed[1].contains("再检查一遍"));
}

#[test]
fn bplus_notes_cadence_uses_compact_heartbeat_on_steady_turns_and_expands_on_change_compaction_and_nudge()
 {
    let connection = tail_connection();
    let directory = tempfile::tempdir().unwrap();
    record(
        &connection,
        "input",
        json!({"role":"user","content":"start"}),
    );
    note(&connection, "n1", "step one");
    note(&connection, "n2", "step two");

    // Failed attempt before any response_output: retry must STILL get full notes.
    let _failed = request_tail::append(&connection, "th", None)
        .unwrap()
        .unwrap();
    let t1 = request_tail::append(&connection, "th", None)
        .unwrap()
        .unwrap();
    let c1 = compile_thread_context(&connection, directory.path(), "th", t1).unwrap();
    let t1_text = tail_text(&c1.items);
    assert!(t1_text.contains("Sticky notes (2):"), "{t1_text}");
    assert!(
        t1_text.contains("step one") && t1_text.contains("step two"),
        "{t1_text}"
    );

    // Turn 1 produces output; Turn 2 has unchanged notes and no nudge -> compact heartbeat.
    record(
        &connection,
        "response_output",
        json!({"type":"function_call","call_id":"c1","name":"bash","arguments":"{}"}),
    );
    record(
        &connection,
        "tool_output",
        json!({"type":"function_call_output","call_id":"c1","output":"ok"}),
    );
    let t2 = request_tail::append(&connection, "th", None)
        .unwrap()
        .unwrap();
    let c2 = compile_thread_context(&connection, directory.path(), "th", t2).unwrap();
    // Exact prefix match against Turn 1.
    assert_eq!(&c2.items[..c1.items.len()], &c1.items[..]);
    let t2_text = tail_text(&c2.items);
    assert!(!t2_text.contains("Sticky notes"), "{t2_text}");
    assert!(t2_text.contains("Open notes: 2."), "{t2_text}");
    assert_eq!(notes_lines(&c2.items).len(), 1);

    // Turn 2 produces output, note n1 is crossed out -> Turn 3 expands full remaining notes.
    record(
        &connection,
        "response_output",
        json!({"type":"function_call","call_id":"c2","name":"cross_out_notes","arguments":"{}"}),
    );
    connection
        .execute("UPDATE notes SET done_at=2 WHERE id='n1'", [])
        .unwrap();
    record(
        &connection,
        "tool_output",
        json!({"type":"function_call_output","call_id":"c2","output":"ok"}),
    );
    let t3 = request_tail::append(&connection, "th", None)
        .unwrap()
        .unwrap();
    let c3 = compile_thread_context(&connection, directory.path(), "th", t3).unwrap();
    assert_eq!(&c3.items[..c2.items.len()], &c2.items[..]);
    let t3_text = tail_text(&c3.items);
    assert!(t3_text.contains("Sticky notes (1):"), "{t3_text}");
    assert!(
        t3_text.contains("step two") && !t3_text.contains("step one"),
        "{t3_text}"
    );

    // Turn 3 produces output; Turn 4 unchanged -> back to compact heartbeat.
    record(
        &connection,
        "response_output",
        json!({"type":"message","role":"assistant","content":[{"type":"output_text","text":"working"}]}),
    );
    let t4 = request_tail::append(&connection, "th", None)
        .unwrap()
        .unwrap();
    let c4 = compile_thread_context(&connection, directory.path(), "th", t4).unwrap();
    assert_eq!(&c4.items[..c3.items.len()], &c3.items[..]);
    let t4_text = tail_text(&c4.items);
    assert!(!t4_text.contains("Sticky notes"), "{t4_text}");
    assert!(t4_text.contains("Open notes: 1."), "{t4_text}");

    // Continuation nudge ALWAYS expands full remaining notes even when unchanged.
    record(
        &connection,
        "response_output",
        json!({"type":"message","role":"assistant","content":[{"type":"output_text","text":"all done"}]}),
    );
    let t5 = request_tail::append(&connection, "th", Some("[Runtime continuation]"))
        .unwrap()
        .unwrap();
    let c5 = compile_thread_context(&connection, directory.path(), "th", t5).unwrap();
    assert_eq!(&c5.items[..c4.items.len()], &c4.items[..]);
    let t5_text = tail_text(&c5.items);
    assert!(t5_text.contains("Sticky notes (1):"), "{t5_text}");
    assert!(t5_text.contains("[Runtime continuation]"), "{t5_text}");

    // Compaction checkpoint resets the replay window -> first tail after checkpoint expands full notes.
    record(
        &connection,
        "response_output",
        json!({"type":"message","role":"assistant","content":[{"type":"output_text","text":"compacting"}]}),
    );
    record(
        &connection,
        "checkpoint",
        json!({"role":"developer","content":"Compacted summary"}),
    );
    let t6 = request_tail::append(&connection, "th", None)
        .unwrap()
        .unwrap();
    let c6 = compile_thread_context(&connection, directory.path(), "th", t6).unwrap();
    let t6_text = tail_text(&c6.items);
    assert!(t6_text.contains("Sticky notes (1):"), "{t6_text}");
    assert!(t6_text.contains("step two"), "{t6_text}");
}

#[test]
fn a_thread_without_notes_still_reads_its_own_spend() {
    let connection = tail_connection();
    let directory = tempfile::tempdir().unwrap();
    let head = record(&connection, "input", json!({"role":"user","content":"go"}));
    let tail = request_tail::append(&connection, "th", None)
        .unwrap()
        .unwrap();
    // The tail is not a protocol record: it never advances the replay tail on
    // its own, it only ends the range this request compiles.
    assert_eq!(latest_protocol_record_id(&connection, "th").unwrap(), head);
    let compiled = compile_thread_context(&connection, directory.path(), "th", tail).unwrap();
    assert_eq!(compiled.items.len(), 2);
    let text = tail_text(&compiled.items);
    assert!(text.starts_with("[spend]"), "{text}");
    assert!(notes_lines(&compiled.items).is_empty());
}

#[test]
fn the_tail_names_what_the_thread_spent_and_what_settled() {
    let connection = tail_connection();
    let directory = tempfile::tempdir().unwrap();
    record(&connection, "input", json!({"role":"user","content":"go"}));
    let settled = audit(&connection, 1_000, 200, 800);
    connection
        .execute(
            "UPDATE reasoning_audits SET cost_usd_nanos=250000000 WHERE id=?",
            params![settled],
        )
        .unwrap();
    let tail = request_tail::append(&connection, "th", None)
        .unwrap()
        .unwrap();
    let compiled = compile_thread_context(&connection, directory.path(), "th", tail).unwrap();
    let text = tail_text(&compiled.items);
    assert!(text.contains("1.2k tokens total"), "{text}");
    assert!(text.contains("1.0k in / 200 out"), "{text}");
    assert!(text.contains("cache 80%"), "{text}");
    assert!(text.contains("$0.25"), "{text}");
    assert!(text.contains("Last request 1.0k tokens / $0.25"), "{text}");
}

#[test]
fn an_unsettled_call_is_never_reported_as_free() {
    let connection = tail_connection();
    let directory = tempfile::tempdir().unwrap();
    record(&connection, "input", json!({"role":"user","content":"go"}));
    let settled = audit(&connection, 1_000, 100, 0);
    connection
        .execute(
            "UPDATE reasoning_audits SET cost_usd_nanos=100000000 WHERE id=?",
            params![settled],
        )
        .unwrap();
    audit(&connection, 2_000, 300, 0);
    let tail = request_tail::append(&connection, "th", None)
        .unwrap()
        .unwrap();
    let compiled = compile_thread_context(&connection, directory.path(), "th", tail).unwrap();
    let text = tail_text(&compiled.items);
    assert!(
        text.contains("$0.10 settled over 1 of 2 requests"),
        "{text}"
    );
}

#[test]
fn the_context_sentence_warns_before_a_compaction() {
    let connection = tail_connection();
    let directory = tempfile::tempdir().unwrap();
    record(&connection, "input", json!({"role":"user","content":"go"}));
    connection
        .execute(
            "UPDATE threads SET context_budget_tokens=1000 WHERE id='th'",
            [],
        )
        .unwrap();
    audit(&connection, 900, 10, 0);
    let tail = request_tail::append(&connection, "th", None)
        .unwrap()
        .unwrap();
    let compiled = compile_thread_context(&connection, directory.path(), "th", tail).unwrap();
    let text = tail_text(&compiled.items);
    assert!(
        text.contains("Context 900 of the 1.0k budget (90%)"),
        "{text}"
    );
    assert!(
        text.contains("About 10 more requests at the current rate."),
        "{text}"
    );
    assert!(text.contains("Compaction is close"), "{text}");
    // The pressure line names the way out. Telling a Thread whose context is
    // nearly gone to end the turn tidily is how it learns to stop early instead.
    assert!(text.contains("compact_context"), "{text}");
    assert!(
        text.contains("instead of trading a small piece of work"),
        "{text}"
    );
}

#[test]
fn the_context_sentence_counts_the_requests_the_budget_still_buys() {
    let connection = tail_connection();
    let directory = tempfile::tempdir().unwrap();
    record(&connection, "input", json!({"role":"user","content":"go"}));
    connection
        .execute(
            "UPDATE threads SET context_budget_tokens=1000 WHERE id='th'",
            [],
        )
        .unwrap();
    audit(&connection, 100, 100, 0);
    let tail = request_tail::append(&connection, "th", None)
        .unwrap()
        .unwrap();
    let compiled = compile_thread_context(&connection, directory.path(), "th", tail).unwrap();
    let text = tail_text(&compiled.items);
    assert!(
        text.contains("About 9 more requests at the current rate."),
        "{text}"
    );
    assert!(
        text.contains("Context 100 of the 1.0k budget (10%)"),
        "{text}"
    );
    assert!(!text.contains("Compaction is close"), "{text}");
}

#[test]
fn the_continuation_nudge_is_frozen_into_the_tail() {
    let connection = tail_connection();
    let directory = tempfile::tempdir().unwrap();
    record(&connection, "input", json!({"role":"user","content":"go"}));
    note(&connection, "n1", "完成交付");
    let nudge = "The Thread still owes 1 open note. Cross out what you finished.";
    let tail = request_tail::append(&connection, "th", Some(nudge))
        .unwrap()
        .unwrap();
    let compiled = compile_thread_context(&connection, directory.path(), "th", tail).unwrap();
    let text = tail_text(&compiled.items);
    assert!(text.ends_with(nudge), "{text}");
    // The nudge is the last thing in the request, and it is a record.
    let stored: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM history_records WHERE payload LIKE '%still owes%'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(stored, 1);
}

#[test]
fn the_estimator_counts_exactly_the_tail_the_compiler_replays() {
    let connection = tail_connection();
    let head = record(&connection, "input", json!({"role":"user","content":"go"}));
    note(&connection, "n1", "完成交付");
    let tail = request_tail::append(&connection, "th", None)
        .unwrap()
        .unwrap();
    let with_tail = estimate_range_bytes(&connection, "th", head, tail).unwrap();
    let without_tail = estimate_range_bytes(&connection, "th", head, tail - 1).unwrap();
    assert!(with_tail > without_tail);
    assert_eq!(tail - 1, head);
}

#[test]
fn the_spend_line_follows_the_audit_rows() {
    let connection = tail_connection();
    let directory = tempfile::tempdir().unwrap();
    record(&connection, "input", json!({"role":"user","content":"go"}));
    let settled = audit(&connection, 1_000, 100, 900);
    connection
        .execute(
            "UPDATE reasoning_audits SET cost_usd_nanos=200000000 WHERE id=?",
            params![settled],
        )
        .unwrap();
    let line = |connection: &Connection| {
        let tail = request_tail::append(connection, "th", None)
            .unwrap()
            .unwrap();
        tail_text(
            &compile_thread_context(connection, directory.path(), "th", tail)
                .unwrap()
                .items,
        )
    };
    let text = line(&connection);
    assert!(text.contains("$0.20"), "{text}");
    assert!(text.contains("1.1k tokens total"), "{text}");

    // A settlement that lands late is counted too: the aggregate is recomputed,
    // never carried forward.
    connection
        .execute(
            "UPDATE reasoning_audits SET cost_usd_nanos=50000000 WHERE id=?",
            params![settled],
        )
        .unwrap();
    let text = line(&connection);
    assert!(text.contains("$0.05"), "{text}");

    // Deleting the audit row takes its contribution with it.
    connection
        .execute("DELETE FROM reasoning_audits WHERE id=?", params![settled])
        .unwrap();
    let text = line(&connection);
    assert!(text.contains("Nothing spent yet"), "{text}");
}

#[test]
fn an_old_database_drops_the_rollup_and_still_reports_spend() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("old.sqlite3");
    let connection = open_user(&path, true).unwrap();
    connection
        .execute(
            "INSERT INTO threads(id,title,model,status,created_at,updated_at)
             VALUES('old','O','m','idle',1,1)",
            [],
        )
        .unwrap();
    persist_history_record(
        &connection,
        HistoryRecordInsert {
            thread_id: "old",
            kind: "input",
            payload: &json!({"role":"user","content":"go"}),
            created_at: now(),
        },
    )
    .unwrap();
    connection
        .execute(
            "INSERT INTO reasoning_audits(thread_id,request_kind,model,status,started_at,
                                          input_tokens,output_tokens,cached_tokens,cost_usd_nanos)
             VALUES('old','inference','m','completed',1,1000,100,900,50000000)",
            [],
        )
        .unwrap();
    // The shape v0.6.78 left behind: the derived table and one of its triggers.
    connection
        .execute_batch(
            "CREATE TABLE thread_rollup (thread_id TEXT PRIMARY KEY, requests INTEGER NOT NULL DEFAULT 0);
             CREATE TRIGGER thread_rollup_audit_insert AFTER INSERT ON reasoning_audits BEGIN SELECT 1; END;
             PRAGMA user_version = 58;",
        )
        .unwrap();
    drop(connection);

    let reopened = open_user(&path, true).unwrap();
    let version: i64 = reopened
        .query_row("PRAGMA user_version", [], |row| row.get(0))
        .unwrap();
    assert_eq!(version, USER_SCHEMA_VERSION);
    let objects: i64 = reopened
        .query_row(
            "SELECT COUNT(*) FROM sqlite_schema WHERE name LIKE 'thread_rollup%'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(objects, 0, "the derived table and its triggers are gone");

    let directory = tempfile::tempdir().unwrap();
    let tail = request_tail::append(&reopened, "old", None)
        .unwrap()
        .unwrap();
    let compiled = compile_thread_context(&reopened, directory.path(), "old", tail).unwrap();
    let text = tail_text(&compiled.items);
    assert!(text.contains("$0.05"), "{text}");
}

/// The tail is the only place a Thread can learn how long it has been going:
/// its notes say what to do, its spend says how much is gone, and neither
/// answers "how long have I been on this".
#[test]
fn the_tail_reports_how_long_the_last_request_and_this_turn_took() {
    let connection = tail_connection();
    let directory = tempfile::tempdir().unwrap();
    let opened = now() - 200;
    record_at(
        &connection,
        "input",
        json!({"role":"user","content":"go"}),
        opened,
    );
    audit_at(&connection, opened + 20, 41, 1_000);
    let tail = request_tail::append(&connection, "th", None)
        .unwrap()
        .unwrap();
    let compiled = compile_thread_context(&connection, directory.path(), "th", tail).unwrap();
    let text = tail_text(&compiled.items);
    assert!(text.contains("Last request 1.0k tokens in 41s"), "{text}");
    assert!(text.contains("This turn: 1 request over 3m"), "{text}");
    assert!(text.contains("UTC"), "{text}");
}

/// An attempt that never finished, or one whose timestamps predate this turn,
/// leaves the clock silent rather than reporting a fabricated zero.
#[test]
fn a_request_without_a_finish_reports_no_duration() {
    let connection = tail_connection();
    let directory = tempfile::tempdir().unwrap();
    record(&connection, "input", json!({"role":"user","content":"go"}));
    audit(&connection, 1_000, 100, 0);
    let tail = request_tail::append(&connection, "th", None)
        .unwrap()
        .unwrap();
    let compiled = compile_thread_context(&connection, directory.path(), "th", tail).unwrap();
    let text = tail_text(&compiled.items);
    assert!(text.contains("Last request 1.0k tokens."), "{text}");
    assert!(!text.contains(" in 0s"), "{text}");
}

/// Silence is only worth a clause when the Thread was actually asleep: a Thread
/// resumed a day later is a new session, and must not carry the old momentum.
#[test]
fn a_long_silence_is_named_and_a_short_one_is_not() {
    let connection = tail_connection();
    let directory = tempfile::tempdir().unwrap();
    let opened = now() - 60;
    record_at(
        &connection,
        "response_output",
        json!({"type":"message"}),
        opened - 90_000,
    );
    record_at(
        &connection,
        "input",
        json!({"role":"user","content":"go"}),
        opened,
    );
    audit_at(&connection, opened + 1, 5, 500);
    let tail = request_tail::append(&connection, "th", None)
        .unwrap()
        .unwrap();
    let compiled = compile_thread_context(&connection, directory.path(), "th", tail).unwrap();
    let text = tail_text(&compiled.items);
    assert!(
        text.contains("It sat quiet for 1d01h before this turn."),
        "{text}"
    );

    // Five minutes of silence is a conversation still in progress.
    let connection = tail_connection();
    let directory = tempfile::tempdir().unwrap();
    let opened = now() - 60;
    record_at(
        &connection,
        "response_output",
        json!({"type":"message"}),
        opened - 300,
    );
    record_at(
        &connection,
        "input",
        json!({"role":"user","content":"go"}),
        opened,
    );
    audit_at(&connection, opened + 1, 5, 500);
    let tail = request_tail::append(&connection, "th", None)
        .unwrap()
        .unwrap();
    let compiled = compile_thread_context(&connection, directory.path(), "th", tail).unwrap();
    assert!(!tail_text(&compiled.items).contains("sat quiet"), "{text}");
}

/// The first request of a turn has no earlier request to count, so the tail
/// reads only the clock rather than announcing "0 requests".
#[test]
fn a_fresh_thread_reads_only_the_time() {
    let connection = tail_connection();
    let directory = tempfile::tempdir().unwrap();
    record(&connection, "input", json!({"role":"user","content":"go"}));
    let tail = request_tail::append(&connection, "th", None)
        .unwrap()
        .unwrap();
    let compiled = compile_thread_context(&connection, directory.path(), "th", tail).unwrap();
    let text = tail_text(&compiled.items);
    assert!(text.contains("It is now"), "{text}");
    assert!(text.contains("UTC"), "{text}");
    assert!(!text.contains("This turn"), "{text}");
}

/// The request right after a compaction replays the checkpoint and the tail and
/// nothing else: no user, assistant, or tool turn. A strict upstream refuses a
/// request with nothing to answer — Gemini's `contents` and Anthropic's
/// `messages` must both be non-empty — and the tail is that turn.
#[test]
fn a_checkpoint_only_range_replays_its_tail_as_the_user_turn() {
    let connection = tail_connection();
    let directory = tempfile::tempdir().unwrap();
    record(&connection, "input", json!({"role":"user","content":"go"}));
    record(
        &connection,
        "checkpoint",
        json!({"role":"developer","content":"# Durable working context\n\n## Current objective and next step\n- keep going"}),
    );
    note(&connection, "n1", "完成交付");
    let tail = request_tail::append(&connection, "th", None)
        .unwrap()
        .unwrap();
    let compiled = compile_thread_context(&connection, directory.path(), "th", tail).unwrap();
    assert_eq!(compiled.items.len(), 2);
    assert_eq!(compiled.items[0]["role"], "developer");
    let last = compiled.items.last().unwrap();
    assert_eq!(last["role"], "user");
    let text = last["content"].as_str().unwrap();
    assert!(text.contains("完成交付"), "{text}");
    assert!(text.contains("[spend]"), "{text}");
}

/// A range that still holds the user's message reads the tail as a user turn
/// too: one role for every request, so the prefix before it keeps matching.
#[test]
fn a_range_that_holds_a_conversation_reads_the_tail_as_a_user_turn() {
    let connection = tail_connection();
    let directory = tempfile::tempdir().unwrap();
    record(
        &connection,
        "checkpoint",
        json!({"role":"developer","content":"# Durable working context"}),
    );
    record(
        &connection,
        "input",
        json!({"role":"user","content":"next"}),
    );
    let tail = request_tail::append(&connection, "th", None)
        .unwrap()
        .unwrap();
    let compiled = compile_thread_context(&connection, directory.path(), "th", tail).unwrap();
    assert_eq!(compiled.items.last().unwrap()["role"], "user");
}

/// A tool answer is a turn too, and the tail after it is still a user turn: the
/// role never depends on what the range happens to hold.
#[test]
fn a_tool_answer_alone_still_reads_the_tail_as_a_user_turn() {
    let connection = tail_connection();
    record(
        &connection,
        "checkpoint",
        json!({"role":"developer","content":"# Durable working context"}),
    );
    record(
        &connection,
        "response_output",
        json!({"type":"function_call","call_id":"c1","name":"bash","arguments":"{}"}),
    );
    record(
        &connection,
        "tool_output",
        json!({"type":"function_call_output","call_id":"c1","output":"ok"}),
    );
    let tail = request_tail::append(&connection, "th", None)
        .unwrap()
        .unwrap();
    let payload: String = connection
        .query_row(
            "SELECT payload FROM history_records WHERE id=?",
            [tail],
            |row| row.get(0),
        )
        .unwrap();
    let message = request_tail::message(&serde_json::from_str::<Value>(&payload).unwrap()).unwrap();
    assert_eq!(message["role"], "user");
}

/// Records frozen before the role was written replay as they always did: the
/// fallback is the role they actually were, not the one new tails use.
#[test]
fn a_tail_without_a_frozen_role_keeps_the_developer_role() {
    let payload = json!({"type": "request_tail", "text": "[spend] $0.00", "spend": null});
    let message = request_tail::message(&payload).unwrap();
    assert_eq!(message["role"], "developer");
    assert_eq!(message["content"], "[spend] $0.00");
}

fn failed_audit(
    connection: &Connection,
    started_at: i64,
    seconds: i64,
    idx_tail: i64,
    error: &str,
    snapshot: Option<Value>,
) -> i64 {
    connection
        .execute(
            "INSERT INTO reasoning_audits(thread_id,request_kind,model,status,started_at,
                                          finished_at,idx_tail,error)
             VALUES('th','inference','model','failed',?,?,?,?)",
            params![started_at, started_at + seconds, idx_tail, error],
        )
        .unwrap();
    let audit_id = connection.last_insert_rowid();
    if let Some(snapshot) = snapshot {
        connection
            .execute(
                "INSERT INTO response_states(audit_id,snapshot) VALUES(?,?)",
                params![audit_id, snapshot.to_string()],
            )
            .unwrap();
    }
    audit_id
}

#[test]
fn first_zero_output_stream_timeout_does_not_inject_retry_notice() {
    let connection = tail_connection();
    let directory = tempfile::tempdir().unwrap();
    record(&connection, "input", json!({"role":"user","content":"go"}));
    let first_tail = request_tail::append(&connection, "th", None)
        .unwrap()
        .unwrap();
    failed_audit(
        &connection,
        1_000,
        240,
        first_tail,
        "upstream Responses stream: idle timeout waiting for SSE",
        Some(json!({"output": [], "error": {"code": "timeout"}})),
    );
    let second_tail = request_tail::append(&connection, "th", None)
        .unwrap()
        .unwrap();
    let compiled =
        compile_thread_context(&connection, directory.path(), "th", second_tail).unwrap();
    let text = tail_text(&compiled.items);
    assert!(!text.contains("[Runtime retry notice"), "{text}");
}

#[test]
fn second_zero_output_stream_timeout_injects_retry_notice_in_user_tail() {
    let connection = tail_connection();
    let directory = tempfile::tempdir().unwrap();
    record(&connection, "input", json!({"role":"user","content":"go"}));
    let tail_1 = request_tail::append(&connection, "th", None)
        .unwrap()
        .unwrap();
    failed_audit(
        &connection,
        1_000,
        240,
        tail_1,
        "upstream Responses stream: idle timeout waiting for SSE",
        Some(json!({"output": [], "error": {"code": "timeout"}})),
    );
    let tail_2 = request_tail::append(&connection, "th", None)
        .unwrap()
        .unwrap();
    failed_audit(
        &connection,
        1_250,
        242,
        tail_2,
        "upstream Responses stream: idle timeout waiting for SSE",
        Some(json!({"output": [], "error": {"code": "timeout"}})),
    );
    let tail_3 = request_tail::append(&connection, "th", None)
        .unwrap()
        .unwrap();
    let compiled = compile_thread_context(&connection, directory.path(), "th", tail_3).unwrap();
    let last = compiled.items.last().unwrap();
    assert_eq!(last["role"], "user");
    let text = last["content"].as_str().unwrap();
    assert!(text.contains("[Runtime retry notice"), "{text}");
    assert!(text.contains("last 2 attempts"), "{text}");
    assert!(text.contains("4m02s"), "{text}");
    assert!(text.contains("before any output arrived"), "{text}");
    assert!(
        text.contains("split it into smaller incremental steps"),
        "{text}"
    );
}

#[test]
fn stream_timeout_after_partial_reasoning_injects_retry_notice_on_first_retry() {
    let connection = tail_connection();
    let directory = tempfile::tempdir().unwrap();
    record(
        &connection,
        "input",
        json!({"role":"user","content":"write paper"}),
    );
    let tail_1 = request_tail::append(&connection, "th", None)
        .unwrap()
        .unwrap();
    failed_audit(
        &connection,
        1_000,
        245,
        tail_1,
        "upstream Responses stream: idle timeout waiting for SSE",
        Some(json!({
            "output": [{
                "item": {"id": "rs_1", "type": "reasoning", "status": "in_progress", "summary": [{"type": "summary_text", "text": "planning"}]},
                "done": false,
                "record_id": null
            }],
            "error": {"code": "timeout"}
        })),
    );
    let tail_2 = request_tail::append(&connection, "th", None)
        .unwrap()
        .unwrap();
    let compiled = compile_thread_context(&connection, directory.path(), "th", tail_2).unwrap();
    let last = compiled.items.last().unwrap();
    assert_eq!(last["role"], "user");
    let text = last["content"].as_str().unwrap();
    assert!(text.contains("[Runtime retry notice"), "{text}");
    assert!(text.contains("previous attempt"), "{text}");
    assert!(
        text.contains("timed out waiting for the next SSE frame"),
        "{text}"
    );
    assert!(text.contains("4m05s"), "{text}");
    assert!(
        text.contains("partial reasoning had already arrived"),
        "{text}"
    );
    assert!(
        text.contains("split it into smaller incremental steps"),
        "{text}"
    );
}

#[test]
fn stream_closed_after_partial_output_injects_retry_notice() {
    let connection = tail_connection();
    let directory = tempfile::tempdir().unwrap();
    record(
        &connection,
        "input",
        json!({"role":"user","content":"generate code"}),
    );
    let tail_1 = request_tail::append(&connection, "th", None)
        .unwrap()
        .unwrap();
    failed_audit(
        &connection,
        1_000,
        180,
        tail_1,
        "upstream Responses stream: stream closed before response.completed",
        Some(json!({
            "output": [{
                "item": {"id": "fc_1", "type": "function_call", "call_id": "c1", "name": "bash", "arguments": "{\"command\":\"..."},
                "done": false,
                "record_id": null
            }],
            "error": {"code": "closed"}
        })),
    );
    let tail_2 = request_tail::append(&connection, "th", None)
        .unwrap()
        .unwrap();
    let compiled = compile_thread_context(&connection, directory.path(), "th", tail_2).unwrap();
    let text = tail_text(&compiled.items);
    assert!(text.contains("[Runtime retry notice"), "{text}");
    assert!(
        text.contains("stream closed before response.completed"),
        "{text}"
    );
    assert!(text.contains("3m00s"), "{text}");
    assert!(
        text.contains("partial output had already arrived"),
        "{text}"
    );
}

#[test]
fn non_stream_errors_stay_silent_while_restart_preserves_prior_timeout_notice() {
    let connection = tail_connection();
    let directory = tempfile::tempdir().unwrap();
    record(&connection, "input", json!({"role":"user","content":"go"}));
    let tail_1 = request_tail::append(&connection, "th", None)
        .unwrap()
        .unwrap();
    failed_audit(
        &connection,
        1_000,
        2,
        tail_1,
        "upstream Responses request failed with 429: rate limit",
        None,
    );
    let tail_2 = request_tail::append(&connection, "th", None)
        .unwrap()
        .unwrap();
    let compiled = compile_thread_context(&connection, directory.path(), "th", tail_2).unwrap();
    assert!(!tail_text(&compiled.items).contains("[Runtime retry notice"));

    failed_audit(
        &connection,
        1_010,
        245,
        tail_2,
        "upstream Responses stream: idle timeout waiting for SSE",
        Some(json!({
            "output": [{"item": {"id": "rs_1", "type": "reasoning"}, "done": false, "record_id": null}],
            "error": {"code": "timeout"}
        })),
    );
    let tail_3 = request_tail::append(&connection, "th", None)
        .unwrap()
        .unwrap();
    failed_audit(
        &connection,
        1_260,
        40,
        tail_3,
        "Request interrupted by a Cybion restart",
        None,
    );
    let tail_4 = request_tail::append(&connection, "th", None)
        .unwrap()
        .unwrap();
    let compiled = compile_thread_context(&connection, directory.path(), "th", tail_4).unwrap();
    let text = tail_text(&compiled.items);
    assert!(text.contains("[Runtime retry notice"), "{text}");
    assert!(text.contains("4m05s"), "{text}");
}

#[test]
fn stream_retry_notice_survives_continue_and_clears_after_progress_or_completion() {
    let connection = tail_connection();
    let directory = tempfile::tempdir().unwrap();
    record(&connection, "input", json!({"role":"user","content":"go"}));
    let tail_1 = request_tail::append(&connection, "th", None)
        .unwrap()
        .unwrap();
    failed_audit(
        &connection,
        1_000,
        245,
        tail_1,
        "upstream Responses stream: idle timeout waiting for SSE",
        Some(json!({
            "output": [{"item": {"id": "rs_1", "type": "reasoning"}, "done": false, "record_id": null}],
            "error": {"code": "timeout"}
        })),
    );
    // Clicking Continue records an activity, not protocol progress, so the
    // continued request still informs the model about the previous stall.
    record(
        &connection,
        "activity",
        json!({"type":"thread_control","action":"continue"}),
    );
    let continued_tail = request_tail::append(&connection, "th", None)
        .unwrap()
        .unwrap();
    let compiled =
        compile_thread_context(&connection, directory.path(), "th", continued_tail).unwrap();
    assert!(tail_text(&compiled.items).contains("[Runtime retry notice"));

    // Once a new user input lands, the old stall belongs to an earlier step.
    record(
        &connection,
        "input",
        json!({"role":"user","content":"new task"}),
    );
    let new_turn_tail = request_tail::append(&connection, "th", None)
        .unwrap()
        .unwrap();
    let compiled =
        compile_thread_context(&connection, directory.path(), "th", new_turn_tail).unwrap();
    assert!(!tail_text(&compiled.items).contains("[Runtime retry notice"));

    // A stall followed by a completed inference also clears the notice.
    failed_audit(
        &connection,
        2_000,
        245,
        new_turn_tail,
        "upstream Responses stream: idle timeout waiting for SSE",
        Some(json!({
            "output": [{"item": {"id": "rs_2", "type": "reasoning"}, "done": false, "record_id": null}],
            "error": {"code": "timeout"}
        })),
    );
    audit_at(&connection, 2_260, 15, 1_000);
    let after_ok_tail = request_tail::append(&connection, "th", None)
        .unwrap()
        .unwrap();
    let compiled =
        compile_thread_context(&connection, directory.path(), "th", after_ok_tail).unwrap();
    assert!(!tail_text(&compiled.items).contains("[Runtime retry notice"));
}

#[test]
fn a_checkpoint_resets_the_reported_context_until_a_post_checkpoint_inference_settles() {
    let connection = tail_connection();
    let directory = tempfile::tempdir().unwrap();
    connection
        .execute(
            "UPDATE threads SET context_budget_tokens=1000 WHERE id='th'",
            [],
        )
        .unwrap();
    record(&connection, "input", json!({"role":"user","content":"go"}));
    let pre_tail = request_tail::append(&connection, "th", None)
        .unwrap()
        .unwrap();
    connection
        .execute(
            "INSERT INTO reasoning_audits(thread_id,request_kind,model,status,started_at,
                                          finished_at,idx_head,idx_tail,input_tokens,output_tokens,cached_tokens)
             VALUES('th','inference','model','completed',100,110,1,?,850,20,0)",
            params![pre_tail],
        )
        .unwrap();

    // Before compaction, the tail reports the 85% measured usage and warns.
    let before_cp = request_tail::append(&connection, "th", None)
        .unwrap()
        .unwrap();
    let before_compiled =
        compile_thread_context(&connection, directory.path(), "th", before_cp).unwrap();
    let before_text = tail_text(&before_compiled.items);
    assert!(
        before_text.contains("Context 850 of the 1.0k budget (85%)."),
        "{before_text}"
    );
    assert!(before_text.contains("Compaction is close"), "{before_text}");

    // Compaction writes a small checkpoint and the controller re-injects loaded Manuals.
    let checkpoint = record(
        &connection,
        "checkpoint",
        json!({"role":"developer","content":"# Durable working context\nshort summary"}),
    );
    let reloaded_manual = record(
        &connection,
        "activity",
        json!({"type":"manual_loaded","manual_id":"m1","text":"manual body"}),
    );
    let expected_bytes =
        estimate_range_bytes(&connection, "th", checkpoint, reloaded_manual).unwrap();
    let expected_tokens =
        (expected_bytes + CONTEXT_ESTIMATE_BYTES_PER_TOKEN - 1) / CONTEXT_ESTIMATE_BYTES_PER_TOKEN;
    let expected_share = expected_tokens * 100 / 1000;
    assert!(
        expected_tokens < 200,
        "expected small post-checkpoint estimate, got {expected_tokens}"
    );

    // The very first tail frozen after compaction must report the small post-checkpoint
    // estimate instead of the stale pre-compaction 85% reading.
    let post_tail = request_tail::append(&connection, "th", None)
        .unwrap()
        .unwrap();
    let post_compiled =
        compile_thread_context(&connection, directory.path(), "th", post_tail).unwrap();
    let post_text = tail_text(&post_compiled.items);
    assert!(
        post_text.contains(&format!(
            "Context ~{expected_tokens} of the 1.0k budget ({expected_share}%)."
        )),
        "{post_text}"
    );
    assert!(!post_text.contains("85%"), "{post_text}");
    assert!(!post_text.contains("Compaction is close"), "{post_text}");
    let post_payload: Value = serde_json::from_str(
        &connection
            .query_row(
                "SELECT payload FROM history_records WHERE id=?",
                [post_tail],
                |row| row.get::<_, String>(0),
            )
            .unwrap(),
    )
    .unwrap();
    assert_eq!(post_payload["spend"]["context_tokens"], expected_tokens);

    // Once a post-checkpoint inference reports its actual input tokens, the tail
    // returns to reporting the exact measured number.
    connection
        .execute(
            "INSERT INTO reasoning_audits(thread_id,request_kind,model,status,started_at,
                                          finished_at,idx_head,idx_tail,input_tokens,output_tokens,cached_tokens)
             VALUES('th','inference','model','completed',200,210,?,?,140,15,0)",
            params![checkpoint, post_tail],
        )
        .unwrap();
    let measured_tail = request_tail::append(&connection, "th", None)
        .unwrap()
        .unwrap();
    let measured_compiled =
        compile_thread_context(&connection, directory.path(), "th", measured_tail).unwrap();
    let measured_text = tail_text(&measured_compiled.items);
    assert!(
        measured_text.contains("Context 140 of the 1.0k budget (14%)."),
        "{measured_text}"
    );
    assert!(!measured_text.contains("Context ~"), "{measured_text}");
    let measured_payload: Value = serde_json::from_str(
        &connection
            .query_row(
                "SELECT payload FROM history_records WHERE id=?",
                [measured_tail],
                |row| row.get::<_, String>(0),
            )
            .unwrap(),
    )
    .unwrap();
    assert_eq!(measured_payload["spend"]["context_tokens"], 140);
}

#[test]
fn a_checkpoint_supersedes_a_legacy_inference_audit_without_idx_tail() {
    let connection = tail_connection();
    let directory = tempfile::tempdir().unwrap();
    connection
        .execute(
            "UPDATE threads SET context_budget_tokens=1000 WHERE id='th'",
            [],
        )
        .unwrap();
    record_at(
        &connection,
        "input",
        json!({"role":"user","content":"go"}),
        100,
    );
    // Legacy row with idx_tail=NULL that finished before the checkpoint.
    audit_at(&connection, 110, 5, 900);
    let checkpoint = record_at(
        &connection,
        "checkpoint",
        json!({"role":"developer","content":"# Durable working context\ncompact"}),
        200,
    );
    let tail = request_tail::append(&connection, "th", None)
        .unwrap()
        .unwrap();
    let compiled = compile_thread_context(&connection, directory.path(), "th", tail).unwrap();
    let text = tail_text(&compiled.items);
    let expected_bytes = estimate_range_bytes(&connection, "th", checkpoint, checkpoint).unwrap();
    let expected_tokens =
        (expected_bytes + CONTEXT_ESTIMATE_BYTES_PER_TOKEN - 1) / CONTEXT_ESTIMATE_BYTES_PER_TOKEN;
    assert!(
        text.contains(&format!("Context ~{expected_tokens} of the 1.0k budget")),
        "{text}"
    );
    assert!(!text.contains("90%"), "{text}");
    assert!(!text.contains("Compaction is close"), "{text}");
}
