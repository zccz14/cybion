use super::tests::{create_test_thread, insert_record, test_state};
use super::*;

// A frozen fixture of the deployed schema, independent of new-database DDL.
pub(super) const LEGACY_HISTORY_SCHEMA: &str = r#"
CREATE TABLE history_records (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
  request_input_id INTEGER REFERENCES history_records(id) ON DELETE SET NULL,
  role TEXT NOT NULL CHECK(role IN ('user','assistant','tool','system')),
  content TEXT NOT NULL,
  kind TEXT NOT NULL DEFAULT 'input' CHECK(kind IN ('input','response_output','tool_output','checkpoint','activity')),
  payload TEXT NOT NULL DEFAULT '{}',
  visible INTEGER NOT NULL DEFAULT 1 CHECK(visible IN (0,1)),
  created_at INTEGER NOT NULL
);
CREATE INDEX history_records_request_input ON history_records(request_input_id,id);
"#;

fn legacy_database(version: i64) -> Connection {
    let connection = Connection::open_in_memory().unwrap();
    connection.execute_batch(THREAD_SCHEMA).unwrap();
    connection.execute_batch(LEGACY_HISTORY_SCHEMA).unwrap();
    connection.execute_batch(USER_SCHEMA).unwrap();
    connection.execute_batch(USER_HISTORY_INDEXES).unwrap();
    connection
        .pragma_update(None, "foreign_keys", "ON")
        .unwrap();
    connection
        .pragma_update(None, "user_version", version)
        .unwrap();
    connection.execute_batch(
        "INSERT INTO threads(id,title,model,status,created_at,updated_at) VALUES
         ('a','Alpha','model','idle',1,1),('b','Beta','model','idle',1,1);
         INSERT INTO history_records(id,thread_id,request_input_id,role,content,kind,payload,visible,created_at) VALUES
         (7,'a',NULL,'user','obsolete input','input',' { \"role\":\"user\", \"content\":\"保留原文\" } ',1,101),
         (12,'a',7,'tool','obsolete output','tool_output','{\"type\":\"function_call_output\",\"call_id\":\"call\",\"output\":\"result\"}',0,102),
         (16,'a',7,'system','obsolete activity','activity','not JSON: 数据',1,103),
         (19,'a',NULL,'system','obsolete checkpoint','checkpoint','{\"role\":\"developer\",\"content\":\"checkpoint\"}',0,104),
         (22,'b',NULL,'assistant','obsolete message','response_output','{ \"a\":1, \"a\":2 }',1,105),
         (1000,'b',NULL,'system','deleted','activity','{}',0,106);
         DELETE FROM history_records WHERE id=1000;
         INSERT INTO workers(id,label,token_hash,created_at) VALUES('worker','Worker','hash',1);
         INSERT INTO worker_calls(id,worker_id,thread_id,input_record_id,output_record_id,name,arguments_json,status,created_at)
           VALUES('call','worker','a',7,12,'bash','{}','completed',1);
         INSERT INTO reasoning_audits(id,input_record_id,thread_id,model,status,started_at)
           VALUES(21,7,'a','model','completed',1);
         INSERT INTO response_states(audit_id,snapshot) VALUES(21,'{}');",
    ).unwrap();
    connection
}

fn history_snapshot(connection: &Connection) -> Vec<(i64, String, String, String, i64)> {
    connection
        .prepare("SELECT id,thread_id,kind,payload,created_at FROM history_records ORDER BY id")
        .unwrap()
        .query_map([], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        })
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap()
}

fn assert_core_history_schema(connection: &Connection) {
    let columns = connection
        .prepare("PRAGMA table_info(history_records)")
        .unwrap()
        .query_map([], |row| row.get::<_, String>(1))
        .unwrap()
        .collect::<rusqlite::Result<Vec<_>>>()
        .unwrap();
    assert_eq!(
        columns,
        [
            "id",
            "thread_id",
            "kind",
            "payload",
            "created_at",
            "worker_owner_user_id",
            "worker_grant_id",
            "worker_call_id",
            "worker_input_id",
            "worker_output_phase",
            "worker_screenshot"
        ]
    );
    assert_eq!(
        connection
            .query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))
            .unwrap(),
        USER_SCHEMA_VERSION
    );
    assert_eq!(
        connection
            .query_row("PRAGMA foreign_keys", [], |row| row.get::<_, i64>(0))
            .unwrap(),
        1
    );
    check_user_foreign_keys(connection).unwrap();
    let legacy_objects: i64 = connection.query_row(
        "SELECT COUNT(*) FROM sqlite_schema WHERE name IN ('history_records_request_input','history_turns','history_record_turns')",
        [], |row| row.get(0),
    ).unwrap();
    assert_eq!(legacy_objects, 0);
}

#[test]
fn history_schema_upgrade_preserves_payloads_ids_sequence_and_foreign_keys() {
    let mut fresh = Connection::open_in_memory().unwrap();
    ensure_user_schema(&mut fresh).unwrap();
    assert_core_history_schema(&fresh);

    for version in [7, 8] {
        let mut connection = legacy_database(version);
        let original = history_snapshot(&connection);
        for _ in 0..2 {
            ensure_user_schema(&mut connection).unwrap();
            assert_core_history_schema(&connection);
            assert_eq!(history_snapshot(&connection), original);
            let references: (i64, i64, i64) = connection.query_row(
                "SELECT c.input_record_id,c.output_record_id,a.input_record_id FROM worker_calls c,reasoning_audits a",
                [], |row| Ok((row.get(0)?,row.get(1)?,row.get(2)?)),
            ).unwrap();
            assert_eq!(references, (7, 12, 7));
        }
        let id = persist_history_record(
            &connection,
            HistoryRecordInsert {
                thread_id: "a",
                kind: "input",
                payload: &json!({"role":"user","content":"new input"}),
                created_at: 200,
            },
        )
        .unwrap();
        assert_eq!(id, 1001, "deleted record IDs must never be reused");
        connection
            .execute("DELETE FROM threads WHERE id='a'", [])
            .unwrap();
        assert_eq!(history_snapshot(&connection), vec![original[4].clone()]);
        check_user_foreign_keys(&connection).unwrap();
    }
}

#[test]
fn schema_28_upgrade_drops_the_removed_turn_state_table_and_preserves_history() {
    // A deployed schema 27 database: current tables plus the removed
    // per-Thread x-codex-turn-state cache.
    let mut connection = Connection::open_in_memory().unwrap();
    ensure_user_schema(&mut connection).unwrap();
    connection
        .execute_batch(
            "INSERT INTO threads(id,title,model,status,created_at,updated_at) VALUES('a','Alpha','model','idle',1,1);
             INSERT INTO history_records(id,thread_id,kind,payload,created_at) VALUES(1,'a','input','{\"role\":\"user\",\"content\":\"keep\"}',101);
             CREATE TABLE thread_turn_states (
               thread_id TEXT PRIMARY KEY REFERENCES threads(id) ON DELETE CASCADE,
               upstream_key TEXT NOT NULL,
               value BLOB NOT NULL
             );
             INSERT INTO thread_turn_states(thread_id,upstream_key,value) VALUES('a','key',x'00');
             PRAGMA user_version=27;",
        )
        .unwrap();
    let original = history_snapshot(&connection);
    for _ in 0..2 {
        ensure_user_schema(&mut connection).unwrap();
        assert_core_history_schema(&connection);
        assert_eq!(history_snapshot(&connection), original);
        assert_eq!(
            connection
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_schema WHERE type='table' AND name='thread_turn_states'",
                    [],
                    |row| row.get::<_, i64>(0)
                )
                .unwrap(),
            0
        );
    }
}

#[test]
fn schema_32_upgrade_drops_the_removed_request_header_columns_and_preserves_history() {
    // A deployed schema 31 database: current tables plus the removed per-user
    // User-Agent / originator request header settings.
    let mut connection = Connection::open_in_memory().unwrap();
    ensure_user_schema(&mut connection).unwrap();
    connection
        .execute_batch(
            "INSERT INTO threads(id,title,model,status,created_at,updated_at) VALUES('a','Alpha','model','idle',1,1);
             INSERT INTO history_records(id,thread_id,kind,payload,created_at) VALUES(1,'a','input','{\"role\":\"user\",\"content\":\"keep\"}',101);
             ALTER TABLE integration_settings ADD COLUMN user_agent TEXT NOT NULL DEFAULT '';
             ALTER TABLE integration_settings ADD COLUMN originator TEXT NOT NULL DEFAULT '';
             PRAGMA user_version=31;",
        )
        .unwrap();
    let original = history_snapshot(&connection);
    for _ in 0..2 {
        ensure_user_schema(&mut connection).unwrap();
        assert_core_history_schema(&connection);
        assert_eq!(history_snapshot(&connection), original);
        for name in ["user_agent", "originator"] {
            assert_eq!(
                connection
                    .query_row(
                        "SELECT COUNT(*) FROM pragma_table_info('integration_settings') WHERE name=?",
                        [name],
                        |row| row.get::<_, i64>(0)
                    )
                    .unwrap(),
                0
            );
        }
    }
    // A database from before the settings feature has neither column; the same
    // upgrade must pass without them.
    let mut legacy = Connection::open_in_memory().unwrap();
    ensure_user_schema(&mut legacy).unwrap();
    legacy.pragma_update(None, "user_version", 31).unwrap();
    ensure_user_schema(&mut legacy).unwrap();
}

#[test]
fn schema_36_upgrade_drops_the_removed_ctx_columns_and_preserves_history() {
    // A deployed schema 35 database: current tables plus the removed CTX
    // integration's stored API key columns.
    let mut connection = Connection::open_in_memory().unwrap();
    ensure_user_schema(&mut connection).unwrap();
    connection
        .execute_batch(
            "INSERT INTO threads(id,title,model,status,created_at,updated_at) VALUES('a','Alpha','model','idle',1,1);
             INSERT INTO history_records(id,thread_id,kind,payload,created_at) VALUES(1,'a','input','{\"role\":\"user\",\"content\":\"keep\"}',101);
             ALTER TABLE integration_settings ADD COLUMN ctx_api_key TEXT NOT NULL DEFAULT '';
             ALTER TABLE integration_settings ADD COLUMN ctx_api_key_id TEXT NOT NULL DEFAULT '';
             PRAGMA user_version=35;",
        )
        .unwrap();
    let original = history_snapshot(&connection);
    for _ in 0..2 {
        ensure_user_schema(&mut connection).unwrap();
        assert_core_history_schema(&connection);
        assert_eq!(history_snapshot(&connection), original);
        for name in ["ctx_api_key", "ctx_api_key_id"] {
            assert_eq!(
                connection
                    .query_row(
                        "SELECT COUNT(*) FROM pragma_table_info('integration_settings') WHERE name=?",
                        [name],
                        |row| row.get::<_, i64>(0)
                    )
                    .unwrap(),
                0
            );
        }
    }
}

#[test]
fn schema_38_upgrade_drops_the_removed_custom_tool_ledger_and_preserves_history() {
    // A deployed schema 37 database: current tables plus the removed Custom
    // Tools ledger (the declarative controller-side integration engine).
    let mut connection = Connection::open_in_memory().unwrap();
    ensure_user_schema(&mut connection).unwrap();
    connection
        .execute_batch(
            "INSERT INTO threads(id,title,model,status,created_at,updated_at) VALUES('a','Alpha','model','idle',1,1);
             INSERT INTO history_records(id,thread_id,kind,payload,created_at) VALUES(1,'a','input','{\"role\":\"user\",\"content\":\"keep\"}',101);
             CREATE TABLE custom_tool_calls (
               id TEXT PRIMARY KEY,
               connector_id TEXT NOT NULL,
               tool TEXT NOT NULL,
               thread_id TEXT NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
               input_record_id INTEGER REFERENCES history_records(id) ON DELETE SET NULL,
               responses_call_id TEXT NOT NULL DEFAULT '',
               effect TEXT NOT NULL CHECK(effect IN ('read','send')),
               status TEXT NOT NULL CHECK(status IN ('running','completed','failed','sending','sent')),
               arguments_json TEXT NOT NULL,
               result_json TEXT,
               output_record_id INTEGER REFERENCES history_records(id) ON DELETE SET NULL,
               created_at INTEGER NOT NULL,
               completed_at INTEGER
             );
             CREATE UNIQUE INDEX custom_tool_calls_dedupe
               ON custom_tool_calls(thread_id,input_record_id,responses_call_id);
             CREATE TABLE custom_tool_settings (
               connector_id TEXT PRIMARY KEY,
               values_json TEXT NOT NULL DEFAULT '{}',
               updated_at INTEGER NOT NULL
             );
             INSERT INTO custom_tool_calls(id,connector_id,tool,thread_id,effect,status,arguments_json,created_at)
               VALUES('call','linkit','linkit_send_message','a','send','sent','{}',102);
             PRAGMA user_version=37;",
        )
        .unwrap();
    let original = history_snapshot(&connection);
    for _ in 0..2 {
        ensure_user_schema(&mut connection).unwrap();
        assert_core_history_schema(&connection);
        assert_eq!(history_snapshot(&connection), original);
        assert_eq!(
            connection
                .query_row(
                    "SELECT COUNT(*) FROM sqlite_schema WHERE name IN ('custom_tool_calls','custom_tool_settings','custom_tool_calls_dedupe')",
                    [],
                    |row| row.get::<_, i64>(0)
                )
                .unwrap(),
            0
        );
    }
    // A fresh database never had the tables; the same upgrade must pass.
    let mut fresh = Connection::open_in_memory().unwrap();
    ensure_user_schema(&mut fresh).unwrap();
    assert_eq!(
        fresh
            .query_row(
                "SELECT COUNT(*) FROM sqlite_schema WHERE name IN ('custom_tool_calls','custom_tool_settings')",
                [],
                |row| row.get::<_, i64>(0)
            )
            .unwrap(),
        0
    );
}

#[test]
fn failed_history_schema_upgrade_rolls_back_columns_index_version_and_data() {
    let mut connection = legacy_database(8);
    let original = history_snapshot(&connection);
    connection
        .execute_batch("CREATE VIEW legacy_history_view AS SELECT role FROM history_records")
        .unwrap();
    assert!(ensure_user_schema(&mut connection).is_err());
    assert_eq!(history_snapshot(&connection), original);
    assert_eq!(
        connection
            .query_row("PRAGMA user_version", [], |row| row.get::<_, i64>(0))
            .unwrap(),
        8
    );
    assert_eq!(
        connection
            .query_row(
                "SELECT COUNT(*) FROM pragma_table_info('history_records')",
                [],
                |row| row.get::<_, i64>(0)
            )
            .unwrap(),
        9
    );
    assert_eq!(
        connection
            .query_row(
                "SELECT COUNT(*) FROM sqlite_schema WHERE name='history_records_request_input'",
                [],
                |row| row.get::<_, i64>(0)
            )
            .unwrap(),
        1
    );
    connection
        .execute_batch("DROP VIEW legacy_history_view")
        .unwrap();
    ensure_user_schema(&mut connection).unwrap();
    assert_core_history_schema(&connection);
    assert_eq!(history_snapshot(&connection), original);
}

#[tokio::test]
async fn history_appends_and_restart_recovery_use_only_core_columns() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "core-history-user").unwrap();
    let thread = create_test_thread(&state, &user).await;
    let input_id = user_db(&state, &user, false, {
        let id = thread.id.clone();
        move |connection| {
            Ok(insert_record(
                connection,
                &id,
                "input",
                json!({"role":"user","content":"input"}),
            ))
        }
    })
    .await
    .unwrap();
    let output = [
        ResponseItem::from_value(json!({"type":"reasoning","encrypted_content":"opaque","summary":[{"type":"summary_text","text":"Thought"}]})).unwrap(),
        ResponseItem::from_value(json!({"type":"message","role":"assistant","phase":"final_answer","content":[{"type":"output_text","text":"Answer"}]})).unwrap(),
    ];
    append_response_output_items(&state, &user, &thread, input_id, &output)
        .await
        .unwrap();
    let tool_payload = json!({"type":"function_call_output","call_id":"call","output":"工具输出"});
    let tail = append_tool_output_item(&state, &user, &thread, input_id, &tool_payload)
        .await
        .unwrap();
    let checkpoint = persist_thread_checkpoint(
        &state,
        &user,
        &thread,
        input_id,
        tail,
        "Checkpoint".to_owned(),
    )
    .await
    .unwrap();
    assert!(finalize_request_failure(&state, &user, &thread, input_id, "fixture failure").await);
    user_db(&state, &user, false, {
        let id = thread.id.clone();
        move |connection| {
            connection.execute("UPDATE threads SET status='running' WHERE id=?", [id])?;
            Ok(())
        }
    })
    .await
    .unwrap();
    recover_interrupted_requests(&state.data_dir).unwrap();
    let records = history_for(&state, &user, thread.id.clone(), 0)
        .await
        .unwrap();
    assert_eq!(records.len(), 7);
    assert_eq!(records[1].payload["encrypted_content"], "opaque");
    assert_eq!(records[1].payload["summary"][0]["text"], "Thought");
    assert_eq!(records[2].payload["phase"], "final_answer");
    assert_eq!(records[2].payload["content"][0]["text"], "Answer");
    assert_eq!(records[3].payload, tool_payload);
    assert_eq!(
        records[4].payload,
        json!({"role":"developer","content":"Checkpoint"})
    );
    assert_eq!(records[5].kind, "activity");
    assert_eq!(
        records[5].payload["content"],
        "Request failed: fixture failure"
    );
    assert_eq!(records[6].kind, "activity");
    assert_eq!(
        records[6].payload["content"],
        "Request interrupted by a Cybion restart"
    );
    let data_dir = state.data_dir.clone();
    user_db(&state, &user, false, move |connection| {
        assert_core_history_schema(connection);
        assert_eq!(load_thread(connection, &thread.id)?.status, "running");
        let replay = compile_thread_context(connection, &data_dir, &thread.id, checkpoint)?;
        assert_eq!(
            replay.items,
            vec![json!({"role":"developer","content":"Checkpoint"})]
        );
        Ok(())
    })
    .await
    .unwrap();
}

// Remove sharing additions when an older test constructs a historical fixture
// by downgrading a current database. Production migration never uses this.
pub(super) fn remove_thread_sharing_fixture(c: &Connection) {
    c.execute_batch("DROP TRIGGER IF EXISTS threads_revoke_shares; DROP TABLE IF EXISTS thread_grants; DROP TABLE IF EXISTS shared_threads;").unwrap();
}

pub(super) fn remove_sharing_fixture(c: &Connection) {
    remove_thread_sharing_fixture(c);
    // The rollup triggers reference `workers.deleted_at`, and SQLite refuses to
    // drop a column a trigger still names. A downgraded fixture therefore has
    // to detach them, exactly as a migration does before it rebuilds a table.
    c.execute_batch(USER_ROLLUP_TRIGGERS_DROP).unwrap();
    c.execute_batch(
        "DROP TABLE worker_grants; DROP TABLE shared_workers;
        DROP INDEX history_worker_origin; DROP INDEX history_worker_intent;
        DROP INDEX history_shared_intent_thread;
        DROP INDEX worker_calls_foreign_origin; DROP INDEX worker_calls_queued;
        DROP INDEX worker_calls_pending_output; DROP INDEX worker_calls_created;
        DROP INDEX worker_calls_status_created; DROP INDEX worker_calls_worker_created;
        DROP INDEX worker_calls_insight_range; DROP INDEX history_records_insight_range;
        ALTER TABLE workers DROP COLUMN deleted_at;",
    )
    .unwrap();
    for column in [
        "dispatch_retry_at",
        "caller_user_id",
        "grant_id",
        "delivery_attempted_at",
        "output_discarded",
        "late_output_record_id",
        "late_result",
        "late_output_discarded",
        "failure_code",
    ] {
        c.execute_batch(&format!("ALTER TABLE worker_calls DROP COLUMN {column}"))
            .unwrap();
    }
    for column in [
        "worker_owner_user_id",
        "worker_grant_id",
        "worker_call_id",
        "worker_input_id",
        "worker_output_phase",
        "worker_screenshot",
    ] {
        c.execute_batch(&format!("ALTER TABLE history_records DROP COLUMN {column}"))
            .unwrap();
    }
}

/// Restores the pre-23 `worker_calls` status CHECK so the cancelled-status
/// rebuild has real upgrade work to do. Rows are preserved by the downgrade.
fn downgrade_worker_calls_to_pre_cancelled(c: &Connection) {
    let sql: String = c
        .query_row(
            "SELECT sql FROM sqlite_schema WHERE name='worker_calls'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    let columns = {
        let mut q = c.prepare("PRAGMA table_info(worker_calls)").unwrap();
        q.query_map([], |r| r.get::<_, String>(1))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap()
            .join(",")
    };
    let indexes = {
        let mut q = c
            .prepare("SELECT sql FROM sqlite_schema WHERE type='index' AND tbl_name='worker_calls' AND sql IS NOT NULL")
            .unwrap();
        q.query_map([], |r| r.get::<_, String>(0))
            .unwrap()
            .collect::<rusqlite::Result<Vec<_>>>()
            .unwrap()
    };
    let downgraded = sql
        .replacen("worker_calls", "worker_calls_pre_cancelled", 1)
        .replace(
            "'queued','delivered','cancelled','completed','failed'",
            "'queued','delivered','completed','failed'",
        );
    assert_ne!(downgraded, sql);
    c.execute_batch(&downgraded).unwrap();
    c.execute_batch(&format!("INSERT INTO worker_calls_pre_cancelled({columns}) SELECT {columns} FROM worker_calls; DROP TABLE worker_calls; ALTER TABLE worker_calls_pre_cancelled RENAME TO worker_calls;")).unwrap();
    for sql in indexes {
        c.execute_batch(&sql).unwrap();
    }
}

#[tokio::test]
async fn cancelled_status_upgrade_rebuilds_worker_calls_and_preserves_rows() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "cancelled-upgrade-user").unwrap();
    let thread = create_test_thread(&state, &user).await;
    let thread_id = thread.id.clone();
    user_db(&state, &user, false, move |connection| {
        connection.execute(
            "INSERT INTO workers(id,label,token_hash,created_at) VALUES('worker','Worker','cancelled-fixture',1)",
            [],
        )?;
        connection.execute(
            "INSERT INTO worker_calls(id,worker_id,thread_id,name,arguments_json,status,created_at,result_json) VALUES('kept','worker',?1,'bash','{}','completed',5,'{\"stdout\":\"kept\"}')",
            [&thread_id],
        )?;
        downgrade_worker_calls_to_pre_cancelled(connection);
        remove_thread_sharing_fixture(connection);
        connection.execute_batch("PRAGMA user_version=22;")?;
        ensure_user_schema(connection)?;
        assert_eq!(
            connection.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))?,
            USER_SCHEMA_VERSION
        );
        let kept: (String, String, i64) = connection.query_row(
            "SELECT status,result_json,created_at FROM worker_calls WHERE id='kept'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?;
        assert_eq!(
            kept,
            ("completed".to_owned(), "{\"stdout\":\"kept\"}".to_owned(), 5)
        );
        let notice: i64 = connection.query_row(
            "SELECT COUNT(*) FROM sqlite_schema WHERE type='index' AND name='worker_calls_cancel_notice'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(notice, 1);
        let pending: String = connection.query_row(
            "SELECT sql FROM sqlite_schema WHERE name='worker_calls_pending_output'",
            [],
            |r| r.get(0),
        )?;
        assert!(pending.contains("'cancelled'"), "{pending}");
        connection.execute(
            "UPDATE worker_calls SET status='cancelled',error='kept-cancellable',completed_at=6 WHERE id='kept'",
            [],
        )?;
        Ok(())
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn schema_26_upgrade_adds_dispatch_and_latest_audit_indexes() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "index-upgrade-user").unwrap();
    user_db(&state, &user, true, move |connection| {
        connection.execute_batch(
            "DROP INDEX worker_calls_delivered;
             DROP INDEX reasoning_audits_thread_id;
             PRAGMA user_version=26;",
        )?;
        ensure_user_schema(connection)?;
        assert_eq!(
            connection.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))?,
            USER_SCHEMA_VERSION
        );
        for index in ["worker_calls_delivered", "reasoning_audits_thread_id"] {
            let exists: i64 = connection.query_row(
                "SELECT COUNT(*) FROM sqlite_schema WHERE type='index' AND name=?",
                [index],
                |r| r.get(0),
            )?;
            assert_eq!(exists, 1, "{index}");
        }
        Ok(())
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn schema_29_upgrade_adds_cancel_requested_at_and_rebuilds_the_cancel_notice_index() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "timeout-upgrade-user").unwrap();
    user_db(&state, &user, true, move |connection| {
        connection.execute_batch(
            "DROP INDEX worker_calls_exe_pending;
             DROP INDEX worker_calls_cancel_notice;
             ALTER TABLE worker_calls DROP COLUMN cancel_requested_at;
             CREATE INDEX worker_calls_cancel_notice ON worker_calls(completed_at,id) WHERE status='cancelled' AND cancel_notified_at IS NULL;
             PRAGMA user_version=28;",
        )?;
        ensure_user_schema(connection)?;
        assert_eq!(
            connection.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))?,
            USER_SCHEMA_VERSION
        );
        let column: i64 = connection.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('worker_calls') WHERE name='cancel_requested_at'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(column, 1);
        let sql: String = connection.query_row(
            "SELECT sql FROM sqlite_schema WHERE name='worker_calls_cancel_notice'",
            [],
            |r| r.get(0),
        )?;
        assert!(sql.contains("cancel_requested_at"), "{sql}");
        assert!(sql.contains("worker_boot_id"), "{sql}");
        Ok(())
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn schema_30_upgrade_adds_usage_stats_snapshots_and_insight_indexes() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "usage-stats-upgrade-user").unwrap();
    user_db(&state, &user, true, move |connection| {
        connection.execute_batch(
            "DROP INDEX history_records_insight_range;
             DROP INDEX worker_calls_insight_range;
             DROP TABLE stats_state; DROP TABLE stats_pending; DROP TABLE stats_dirty_hour;
             DROP TABLE stats_hour_audit; DROP TABLE stats_hour_worker; DROP TABLE stats_hour_history;
             DROP TABLE stats_total_audit; DROP TABLE stats_total_worker; DROP TABLE stats_total_history;
             DROP TABLE stats_hour_day;
             DROP TABLE stats_view_totals; DROP TABLE stats_view_model; DROP TABLE stats_view_worker; DROP TABLE stats_view_day;
             PRAGMA user_version=29;",
        )?;
        ensure_user_schema(connection)?;
        assert_eq!(
            connection.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))?,
            USER_SCHEMA_VERSION
        );
        for table in [
            "stats_state",
            "stats_pending",
            "stats_dirty_hour",
            "stats_hour_audit",
            "stats_hour_worker",
            "stats_hour_history",
            "stats_total_audit",
            "stats_total_worker",
            "stats_total_history",
            "stats_hour_day",
            "stats_view_totals",
            "stats_view_model",
            "stats_view_worker",
            "stats_view_day",
        ] {
            let exists: i64 = connection.query_row(
                "SELECT COUNT(*) FROM sqlite_schema WHERE type='table' AND name=?",
                [table],
                |r| r.get(0),
            )?;
            assert_eq!(exists, 1, "{table}");
        }
        for (index, expression) in [
            (
                "history_records_insight_range",
                "length(CAST(payload AS BLOB))",
            ),
            (
                "worker_calls_insight_range",
                "length(CAST(COALESCE(result_json, '') AS BLOB))",
            ),
        ] {
            let sql: String = connection.query_row(
                "SELECT sql FROM sqlite_schema WHERE type='index' AND name=?",
                [index],
                |r| r.get(0),
            )?;
            assert!(sql.contains(expression), "{sql}");
        }
        Ok(())
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn schema_48_upgrade_adds_reasoning_cost_columns_and_keeps_the_audits() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "cost-upgrade-user").unwrap();
    user_db(&state, &user, true, move |connection| {
        connection.execute_batch(
            // A schema 48 database predates the cost-settlement index too, and
            // SQLite refuses to drop a column an index still references.
            "DROP INDEX IF EXISTS reasoning_audits_cost_pending;
             DROP TRIGGER IF EXISTS thread_rollup_audit_insert;
             DROP TRIGGER IF EXISTS thread_rollup_audit_tokens;
             DROP TRIGGER IF EXISTS thread_rollup_audit_cost;
             DROP TRIGGER IF EXISTS thread_rollup_audit_delete;
             DROP TRIGGER IF EXISTS thread_rollup_thread_delete;
             DROP TABLE IF EXISTS thread_rollup;
             ALTER TABLE reasoning_audits DROP COLUMN cost_usd_nanos;
             ALTER TABLE reasoning_audits DROP COLUMN cost_attempts;
             INSERT INTO threads(id,title,model,status,created_at,updated_at) VALUES('t','T','m','idle',1,1);
             INSERT INTO reasoning_audits(id,thread_id,model,status,started_at,request_id)
               VALUES(3,'t','m','completed',1,'req-1');
             PRAGMA user_version=48;",
        )?;
        ensure_user_schema(connection)?;
        assert_eq!(
            connection.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))?,
            USER_SCHEMA_VERSION
        );
        let (cost, attempts, request_id): (Option<i64>, i64, Option<String>) = connection
            .query_row(
                "SELECT cost_usd_nanos,cost_attempts,request_id FROM reasoning_audits WHERE id=3",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )?;
        assert_eq!(cost, None, "an audit keeps no cost it never received");
        assert_eq!(attempts, 0);
        assert_eq!(request_id.as_deref(), Some("req-1"));
        Ok(())
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn schema_50_upgrade_adds_the_loaded_manual_cap_columns() {
    // A deployed schema 50 database: built from the frozen schema 65 DDL with
    // max_loaded_manuals dropped from both tables, then upgraded to current.
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "loaded-cap-upgrade").unwrap();
    let fixture_65 = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/user-schema/65.sql"),
    )
    .unwrap();
    user_db(&state, &user, true, move |connection| {
        let mut legacy = Connection::open_in_memory()?;
        legacy.execute_batch(&fixture_65)?;
        legacy.execute_batch(
            "ALTER TABLE threads DROP COLUMN max_loaded_manuals;
             ALTER TABLE thread_defaults DROP COLUMN max_loaded_manuals;
             INSERT INTO threads(id,title,model,status,created_at,updated_at) VALUES('t','T','m','idle',1,1);
             INSERT INTO thread_defaults(id,model,reasoning_effort,service_tier_fast) VALUES(1,'m','medium',0);
             PRAGMA user_version=50;",
        )?;
        ensure_user_schema(&mut legacy)?;
        assert_eq!(
            legacy.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))?,
            USER_SCHEMA_VERSION
        );
        assert_eq!(
            legacy.query_row(
                "SELECT COUNT(*) FROM pragma_table_info('threads') WHERE name='max_loaded_manuals'",
                [],
                |r| r.get::<_, i64>(0)
            )?,
            1,
            "threads gains the cap column"
        );
        let thread = load_thread(&legacy, "t")?;
        assert_eq!(
            thread.max_loaded_manuals,
            manual_loads::DEFAULT_MAX_LOADED_MANUALS,
            "an existing Thread is frozen to the built-in cap on schema 70"
        );
        let default_preset = load_default_preset(&legacy)?;
        assert_eq!(
            default_preset.max_loaded_manuals,
            manual_loads::DEFAULT_MAX_LOADED_MANUALS,
            "the migrated default preset carries the built-in cap"
        );
        let _ = connection;
        Ok(())
    })
    .await
    .unwrap();
}

#[test]
fn schema_65_upgrade_adds_search_model_and_preserves_history() {
    let fixture_65 = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/user-schema/65.sql"),
    )
    .unwrap();
    for already_present in [false, true] {
        let mut connection = Connection::open_in_memory().unwrap();
        connection.execute_batch(&fixture_65).unwrap();
        connection.execute_batch(
            "INSERT INTO threads(id,title,model,status,created_at,updated_at) VALUES('search-upgrade','Keep me','m','idle',1,1);
             INSERT INTO history_records(thread_id,kind,payload,created_at) VALUES('search-upgrade','input','{\"text\":\"keep history\"}',1);
             INSERT INTO thread_defaults(id,model,reasoning_effort,service_tier_fast) VALUES(1,'m','medium',0);",
        ).unwrap();
        if already_present {
            connection
                .execute_batch(
                    "ALTER TABLE threads ADD COLUMN search_model TEXT;
                     ALTER TABLE thread_defaults ADD COLUMN search_model TEXT;
                     UPDATE thread_defaults SET search_model='openai' WHERE id=1;
                     UPDATE threads SET search_model='deepseek' WHERE id='search-upgrade';",
                )
                .unwrap();
        }
        connection.pragma_update(None, "user_version", 65).unwrap();
        ensure_user_schema(&mut connection).unwrap();
        ensure_user_schema(&mut connection).unwrap();
        assert_eq!(
            connection
                .query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            USER_SCHEMA_VERSION
        );
        let thread = load_thread(&connection, "search-upgrade").unwrap();
        assert_eq!(thread.title, "Keep me");
        assert_eq!(thread.search_model, "deepseek-search");
        let defaults = load_default_preset(&connection).unwrap();
        assert_eq!(
            defaults.search_model,
            if already_present {
                "openai-search"
            } else {
                "deepseek-search"
            }
        );
        assert_eq!(
            connection
                .query_row(
                    "SELECT payload FROM history_records WHERE thread_id='search-upgrade'",
                    [],
                    |r| r.get::<_, String>(0)
                )
                .unwrap(),
            "{\"text\":\"keep history\"}"
        );
    }
}

#[test]
fn schema_69_upgrade_retires_thread_defaults_and_freezes_existing_threads() {
    let fixture_69 = std::fs::read_to_string(
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/user-schema/69.sql"),
    )
    .unwrap();
    let mut connection = Connection::open_in_memory().unwrap();
    connection.execute_batch(&fixture_69).unwrap();
    connection
        .execute_batch(
            r#"INSERT INTO thread_defaults(
                id, model, reasoning_effort, service_tier_fast, context_budget_tokens,
                minimal_mode, image_generation_model, max_loaded_manuals, initial_manual_ids,
                audio_transcription_model, budget_usd_nanos, search_model
             ) VALUES(
                1, 'gpt-6-astra', 'high', 1, 300000,
                1, 'gpt-image-1', 16, '["m-default"]',
                'whisper-1', 5000000000, 'openai-search'
             );
             INSERT INTO thread_presets(name, use_when, settings, created_at, updated_at)
             VALUES(
                'researcher', 'deep research',
                '{"model":"gpt-6-astra","reasoning_effort":"xhigh","service_tier_fast":false,"context_budget_tokens":200000,"minimal_mode":false,"image_generation_model":"","max_loaded_manuals":8,"initial_manual_ids":[],"audio_transcription_model":null,"budget_usd_nanos":1000000000,"search_model":"openai-search"}',
                1, 1
             );
             INSERT INTO threads(id, title, model, reasoning_effort, service_tier_fast, status, created_at, updated_at)
             VALUES('root-inherited', 'Root inherited', 'custom-model', 'low', 0, 'idle', 1, 1);
             INSERT INTO threads(
                id, title, model, reasoning_effort, service_tier_fast, status,
                context_budget_tokens, minimal_mode, image_generation_model, max_loaded_manuals,
                initial_manual_ids, audio_transcription_model, budget_usd_nanos, search_model,
                created_at, updated_at
             ) VALUES(
                'root-pinned', 'Root pinned', 'pinned-model', 'medium', 0, 'idle',
                150000, 0, '', 6, '["m-pinned"]', '', 2000000000, 'deepseek-search', 1, 1
             );
             INSERT INTO threads(id, title, model, status, parent_thread_id, created_at, updated_at)
             VALUES('child-inherited', 'Child inherited', 'custom-model', 'idle', 'root-inherited', 1, 1);"#,
        )
        .unwrap();

    ensure_user_schema(&mut connection).unwrap();
    ensure_user_schema(&mut connection).unwrap();

    assert_eq!(
        connection
            .query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        USER_SCHEMA_VERSION
    );
    let defaults_tables: i64 = connection
        .query_row(
            "SELECT COUNT(*) FROM sqlite_schema WHERE type='table' AND name='thread_defaults'",
            [],
            |r| r.get(0),
        )
        .unwrap();
    assert_eq!(defaults_tables, 0);

    let default_settings = load_default_preset(&connection).unwrap();
    assert_eq!(default_settings.model, "gpt-6-astra");
    assert_eq!(default_settings.reasoning_effort, "high");
    assert!(default_settings.service_tier_fast);
    assert_eq!(default_settings.context_budget_tokens, 300_000);
    assert!(default_settings.minimal_mode);
    assert_eq!(default_settings.image_generation_model, "gpt-image-1");
    assert_eq!(default_settings.max_loaded_manuals, 16);
    assert_eq!(
        default_settings.initial_manual_ids,
        vec!["m-default".to_owned()]
    );
    assert_eq!(
        default_settings.audio_transcription_model.as_deref(),
        Some("whisper-1")
    );
    assert_eq!(default_settings.budget_usd_nanos, 5_000_000_000);
    assert_eq!(default_settings.search_model, "openai-search");

    let root_inherited = load_thread(&connection, "root-inherited").unwrap();
    assert_eq!(root_inherited.model, "custom-model");
    assert_eq!(root_inherited.context_budget_tokens, 300_000);
    assert!(root_inherited.minimal_mode);
    assert_eq!(root_inherited.image_generation_model, "gpt-image-1");
    assert_eq!(root_inherited.max_loaded_manuals, 16);
    assert_eq!(
        root_inherited.initial_manual_ids,
        vec!["m-default".to_owned()]
    );
    assert_eq!(
        root_inherited.audio_transcription_model.as_deref(),
        Some("whisper-1")
    );
    assert_eq!(root_inherited.budget_usd_nanos, 5_000_000_000);
    assert_eq!(root_inherited.search_model, "openai-search");

    let root_pinned = load_thread(&connection, "root-pinned").unwrap();
    assert_eq!(root_pinned.context_budget_tokens, 150_000);
    assert!(!root_pinned.minimal_mode);
    assert_eq!(root_pinned.image_generation_model, "");
    assert_eq!(root_pinned.max_loaded_manuals, 6);
    assert_eq!(root_pinned.initial_manual_ids, vec!["m-pinned".to_owned()]);
    assert_eq!(root_pinned.audio_transcription_model, None);
    assert_eq!(root_pinned.budget_usd_nanos, 2_000_000_000);
    assert_eq!(root_pinned.search_model, "deepseek-search");

    let child_inherited = load_thread(&connection, "child-inherited").unwrap();
    assert_eq!(
        child_inherited.budget_usd_nanos, 0,
        "children never inherit the root default budget on migration"
    );
    assert_eq!(child_inherited.context_budget_tokens, 300_000);
    assert_eq!(child_inherited.search_model, "openai-search");

    let presets = read_thread_presets(&connection).unwrap();
    assert!(
        presets
            .iter()
            .any(|preset| preset.name == "default" && preset.builtin)
    );
    assert!(
        presets
            .iter()
            .any(|preset| preset.name == "researcher" && !preset.builtin)
    );
}

#[test]
fn frozen_released_schemas_upgrade_to_current_columns() {
    type Column = (String, String, bool, Option<String>, i64);
    fn columns(connection: &Connection) -> std::collections::BTreeMap<String, Vec<Column>> {
        let tables: Vec<String> = connection
            .prepare(
                "SELECT name FROM sqlite_schema WHERE type='table' AND name NOT LIKE 'sqlite_%'",
            )
            .unwrap()
            .query_map([], |r| r.get(0))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        tables.into_iter().map(|table| {
            let mut fields = connection.prepare("SELECT name,type,\"notnull\",dflt_value,pk FROM pragma_table_info(?) ORDER BY name").unwrap();
            let fields = fields.query_map([&table], |r| Ok((r.get(0)?,r.get(1)?,r.get(2)?,r.get(3)?,r.get(4)?))).unwrap().collect::<Result<Vec<_>,_>>().unwrap();
            (table,fields)
        }).collect()
    }
    let mut fresh = Connection::open_in_memory().unwrap();
    ensure_user_schema(&mut fresh).unwrap();
    let expected = columns(&fresh);
    let mut latest = 0;
    for entry in std::fs::read_dir(concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/user-schema"
    ))
    .unwrap()
    {
        let path = entry.unwrap().path();
        if path.extension().and_then(|s| s.to_str()) != Some("sql") {
            continue;
        }
        let version: i64 = path.file_stem().unwrap().to_str().unwrap().parse().unwrap();
        let mut old = Connection::open_in_memory().unwrap();
        old.execute_batch(&std::fs::read_to_string(&path).unwrap())
            .unwrap();
        assert_eq!(
            old.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))
                .unwrap(),
            version
        );
        ensure_user_schema(&mut old).unwrap();
        let actual = columns(&old);
        for (table, fields) in &expected {
            let actual_fields = actual
                .get(table)
                .unwrap_or_else(|| panic!("schema {version}: missing table {table}"));
            // Old installations may retain unused columns; every column the
            // current code creates must exist with the same definition.
            for field in fields {
                assert_eq!(
                    actual_fields.iter().find(|f| f.0 == field.0),
                    Some(field),
                    "schema {version}, table {table}: bump USER_SCHEMA_VERSION and add a migration; never rewrite a released fixture"
                );
            }
        }
        latest = latest.max(version);
    }
    assert_eq!(
        latest, USER_SCHEMA_VERSION,
        "add a schema-only snapshot for each new schema version"
    );
}
