use super::*;

fn open_fresh() -> Connection {
    let mut c = Connection::open_in_memory().unwrap();
    ensure_user_schema(&mut c).unwrap();
    c
}

#[test]
fn retire_worker_sharing_uses_foreign_origin_index_and_preserves_owned_data() {
    let mut c = Connection::open_in_memory().unwrap();
    c.execute_batch(include_str!("../../../tests/fixtures/user-schema/80.sql"))
        .unwrap();
    c.execute(
        "INSERT INTO threads(id,title,model,status,created_at,updated_at) VALUES('t1','Owned','gpt-5','idle',100,100)",
        [],
    )
    .unwrap();
    c.execute(
        "INSERT INTO workers(id,label,token_hash,created_at,last_seen_at,status) VALUES('w1','MacMini','tok',100,100,'online')",
        [],
    )
    .unwrap();
    c.execute(
        "INSERT INTO worker_grants(worker_id,grantee_user_id,grant_id,revision,created_at,updated_at) VALUES('w1','u2','g1',1,100,100)",
        [],
    )
    .unwrap();
    c.execute(
        "INSERT INTO shared_workers(owner_user_id,worker_id,label,grant_id,revision,created_at,updated_at) VALUES('u2','w2','Other','g2',1,100,100)",
        [],
    )
    .unwrap();
    c.execute(
        "INSERT INTO worker_calls(id,responses_call_id,worker_id,thread_id,name,arguments_json,status,created_at,result_json) VALUES('own-1','rc-1','w1','t1','bash','{}','completed',3600,'{\"ok\":true}')",
        [],
    )
    .unwrap();
    c.execute(
        "INSERT INTO worker_calls(id,responses_call_id,worker_id,thread_id,caller_user_id,grant_id,name,arguments_json,status,created_at,result_json) VALUES('foreign-1','rc-2','w1','other-thread','u2','g1','bash','{}','completed',7205,'{\"ok\":true}')",
        [],
    )
    .unwrap();
    c.execute(
        "INSERT INTO history_records(thread_id,kind,payload,created_at) VALUES('t1','input','{}',100)",
        [],
    )
    .unwrap();
    c.execute_batch(
        "INSERT INTO stats_state(key,value) VALUES('closed_low',3600),('closed_high',10800);",
    )
    .unwrap();

    let plan: String = c
        .prepare("EXPLAIN QUERY PLAN DELETE FROM worker_calls WHERE caller_user_id IS NOT NULL")
        .unwrap()
        .query_map([], |r| r.get::<_, String>(3))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap()
        .join("\n");
    assert!(
        plan.contains("worker_calls_foreign_origin"),
        "schema 81 cleanup must use the partial index instead of scanning worker_calls: {plan}"
    );

    ensure_user_schema(&mut c).unwrap();
    let version: i64 = c
        .query_row("PRAGMA user_version", [], |r| r.get(0))
        .unwrap();
    assert_eq!(version, USER_SCHEMA_VERSION);

    for table in ["worker_grants", "shared_workers"] {
        let exists: bool = c
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name=?)",
                [table],
                |r| r.get(0),
            )
            .unwrap();
        assert!(!exists, "table {table} must be dropped");
    }
    for index in [
        "worker_calls_foreign_origin",
        "worker_calls_pending_output",
        "history_shared_intent_thread",
        "history_worker_origin",
        "history_worker_intent",
        "worker_grants_unsynced",
    ] {
        let exists: bool = c
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='index' AND name=?)",
                [index],
                |r| r.get(0),
            )
            .unwrap();
        assert!(!exists, "index {index} must be dropped");
    }

    let calls: Vec<String> = c
        .prepare("SELECT id FROM worker_calls ORDER BY id")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(calls, vec!["own-1".to_owned()]);

    let dirty_hours: Vec<i64> = c
        .prepare("SELECT hour FROM stats_dirty_hour ORDER BY hour")
        .unwrap()
        .query_map([], |r| r.get(0))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(dirty_hours, vec![7200]);

    let history_count: i64 = c
        .query_row("SELECT COUNT(*) FROM history_records", [], |r| r.get(0))
        .unwrap();
    assert_eq!(history_count, 1);
}

#[test]
fn stale_sweep_cancels_orphaned_calls_and_keeps_dispatchable_ones() {
    let c = open_fresh();
    c.execute(
        "INSERT INTO workers(id,label,token_hash,created_at,last_seen_at,status) VALUES('w1','Mac','tok1',1,1,'online'),('w-del','Gone','tok2',1,1,'offline')",
        [],
    )
    .unwrap();
    c.execute("UPDATE workers SET deleted_at=10 WHERE id='w-del'", [])
        .unwrap();
    c.execute(
        "INSERT INTO threads(id,title,model,status,created_at,updated_at) VALUES('t-run','Running','gpt-5','running',1,1),('t-idle','Idle','gpt-5','idle',1,1)",
        [],
    )
    .unwrap();
    let active_input = persist_history_record(
        &c,
        HistoryRecordInsert {
            thread_id: "t-run",
            kind: "input",
            payload: &json!({"type":"message","role":"user","content":"hi"}),
            created_at: 1,
        },
    )
    .unwrap();
    c.execute(
        "INSERT INTO machines(id,name,worker_id,command,interval_seconds,thread_id,enabled,created_at) VALUES('m1','Disk','w1','true',60,'t-idle',1,1)",
        [],
    )
    .unwrap();
    c.execute(
        "INSERT INTO worker_calls(id,worker_id,thread_id,input_record_id,name,arguments_json,status,created_at) VALUES
         ('active','w1','t-run',?,'bash','{}','queued',1),
         ('stale-idle','w1','t-idle',?,'bash','{}','queued',2),
         ('stale-deleted','w-del','t-run',?,'bash','{}','queued',3),
         ('ack-delivered','w1','t-idle',?,'bash','{}','delivered',4)",
        params![active_input, active_input, active_input, active_input],
    )
    .unwrap();
    c.execute(
        "UPDATE worker_calls SET received_at=5 WHERE id='ack-delivered'",
        [],
    )
    .unwrap();
    c.execute(
        "INSERT INTO worker_calls(id,worker_id,thread_id,machine_id,name,arguments_json,status,created_at) VALUES('machine-live','w1','t-idle','m1','bash','{}','queued',5)",
        [],
    )
    .unwrap();

    cancel_stale(&c).unwrap();

    let status = |id: &str| -> String {
        c.query_row("SELECT status FROM worker_calls WHERE id=?", [id], |r| {
            r.get(0)
        })
        .unwrap()
    };
    assert_eq!(status("active"), "queued");
    assert_eq!(status("stale-idle"), "cancelled");
    assert_eq!(status("stale-deleted"), "cancelled");
    assert_eq!(status("ack-delivered"), "delivered");
    assert_eq!(status("machine-live"), "queued");
}

#[test]
fn audit_pagination_never_reads_payloads_and_bounds_error_excerpt() {
    let c = open_fresh();
    c.execute(
        "INSERT INTO workers(id,label,token_hash,created_at) VALUES('w1','Mac','tok',1)",
        [],
    )
    .unwrap();
    c.execute(
        "INSERT INTO threads(id,title,model,status,created_at,updated_at) VALUES('t1','Alpha','gpt-5','idle',1,1)",
        [],
    )
    .unwrap();
    let long_error = "x".repeat(2048);
    c.execute(
        "INSERT INTO worker_calls(id,worker_id,thread_id,name,arguments_json,status,result_json,error,created_at) VALUES('c1','w1','t1','bash','{\"command\":\"echo 1\"}','failed','{\"stdout\":\"secret\"}',?,10)",
        [&long_error],
    )
    .unwrap();

    let page = audit_page(&c, WorkerCallAuditQuery::default()).unwrap();
    assert_eq!(page.total, 1);
    assert_eq!(page.items.len(), 1);
    assert_eq!(page.items[0].arguments, Value::Null);
    assert_eq!(page.items[0].result, None);
    assert_eq!(page.items[0].error.as_deref().unwrap().len(), 1024);

    let detail = c
        .query_row(
            &format!("{} WHERE c.id=?1", audit_select(true)),
            ["c1"],
            audit_row,
        )
        .unwrap();
    assert_eq!(detail.arguments, json!({"command": "echo 1"}));
    assert_eq!(detail.result, Some(json!({"stdout": "secret"})));
    assert_eq!(detail.error.as_deref().unwrap().len(), 2048);
}

#[test]
fn schema_fast_path_avoids_writer_lock_and_future_versions_are_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("owner.sqlite3");
    let mut writer = Connection::open(&path).unwrap();
    ensure_user_schema(&mut writer).unwrap();

    let locked = Connection::open(&path).unwrap();
    locked.execute_batch("BEGIN IMMEDIATE").unwrap();
    let mut reader = Connection::open(&path).unwrap();
    reader.busy_timeout(Duration::from_millis(50)).unwrap();
    ensure_user_schema(&mut reader).unwrap();
    locked.execute_batch("ROLLBACK").unwrap();

    writer
        .pragma_update(None, "user_version", USER_SCHEMA_VERSION + 1)
        .unwrap();
    let err = ensure_user_schema(&mut reader).unwrap_err();
    assert_eq!(err.status, StatusCode::INTERNAL_SERVER_ERROR);
}

#[tokio::test]
async fn owned_call_callbacks_require_actual_delivery() {
    let (_dir, state) = super::super::tests::test_state();
    let user = user_for_subject(&state, "delivery-owner").unwrap();
    let worker_id = Uuid::new_v4().to_string();
    let call_id = Uuid::new_v4().to_string();
    user_db(&state, &user, true, {
        let worker_id = worker_id.clone();
        let call_id = call_id.clone();
        move |c| {
            c.execute(
                "INSERT INTO workers(id,label,token_hash,created_at,last_seen_at,status) VALUES(?,'Mac','tok',1,?,'online')",
                params![worker_id, now()],
            )?;
            c.execute(
                "INSERT INTO threads(id,title,model,status,created_at,updated_at) VALUES('t1','T','gpt-5','running',1,1)",
                [],
            )?;
            c.execute(
                "INSERT INTO worker_calls(id,worker_id,thread_id,name,arguments_json,status,created_at) VALUES(?,?,'t1','bash','{}','queued',1)",
                params![call_id, worker_id],
            )?;
            Ok(())
        }
    })
    .await
    .unwrap();

    let err = worker_result(
        State(state.clone()),
        AxumPath((user.id.clone(), worker_id, call_id)),
        axum::Extension(user.clone()),
        Json(WorkerResultInput {
            result: json!({"stdout": "premature"}),
            failed: false,
            error: None,
        }),
    )
    .await
    .unwrap_err();
    assert_eq!(err.status, StatusCode::CONFLICT);
}
