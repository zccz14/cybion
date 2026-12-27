use super::*;

const BATCH: i64 = 32;

/// Legacy schema-22 upgrade for databases predating soft-deleted Workers and
/// queued/audit Worker call columns. Sharing tables and indexes that originally
/// shipped in schema 22 are retired by `retire_worker_sharing` in schema 81.
pub(super) fn migrate_v22(c: &Connection) -> Result<(), ApiError> {
    // Preserve the exact legacy columns, including boot receipts and result bytes.
    let sql: String = c.query_row(
        "SELECT sql FROM sqlite_schema WHERE name='worker_calls'",
        [],
        |r| r.get(0),
    )?;
    let columns = {
        let mut q = c.prepare("PRAGMA table_info(worker_calls)")?;
        q.query_map([], |r| r.get::<_, String>(1))?
            .collect::<rusqlite::Result<Vec<_>>>()?
            .join(",")
    };
    let indexes = {
        let mut q = c.prepare("SELECT sql FROM sqlite_schema WHERE type='index' AND tbl_name='worker_calls' AND sql IS NOT NULL")?;
        q.query_map([], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    let sql = sql
        .replacen("worker_calls", "worker_calls_v22", 1)
        .replace(" REFERENCES threads(id) ON DELETE CASCADE", "")
        .replace(" REFERENCES history_records(id) ON DELETE SET NULL", "")
        .replace(
            " REFERENCES workers(id) ON DELETE CASCADE",
            " REFERENCES workers(id)",
        );
    c.execute_batch(&sql)?;
    c.execute_batch(&format!(
        "INSERT INTO worker_calls_v22({columns}) SELECT {columns} FROM worker_calls; DROP TABLE worker_calls; ALTER TABLE worker_calls_v22 RENAME TO worker_calls;"
    ))?;
    for sql in indexes {
        c.execute_batch(&sql)?;
    }
    c.execute_batch(
        r#"
ALTER TABLE workers ADD COLUMN deleted_at INTEGER;
ALTER TABLE worker_calls ADD COLUMN caller_user_id TEXT;
ALTER TABLE worker_calls ADD COLUMN grant_id TEXT;
ALTER TABLE worker_calls ADD COLUMN delivery_attempted_at INTEGER NOT NULL DEFAULT 0;
ALTER TABLE worker_calls ADD COLUMN dispatch_retry_at INTEGER NOT NULL DEFAULT 0;
ALTER TABLE worker_calls ADD COLUMN output_discarded INTEGER NOT NULL DEFAULT 0;
ALTER TABLE worker_calls ADD COLUMN late_output_record_id INTEGER;
ALTER TABLE worker_calls ADD COLUMN failure_code TEXT;
ALTER TABLE worker_calls ADD COLUMN late_result INTEGER NOT NULL DEFAULT 0;
ALTER TABLE worker_calls ADD COLUMN late_output_discarded INTEGER NOT NULL DEFAULT 0;
ALTER TABLE history_records ADD COLUMN worker_owner_user_id TEXT;
ALTER TABLE history_records ADD COLUMN worker_grant_id TEXT;
ALTER TABLE history_records ADD COLUMN worker_call_id TEXT;
ALTER TABLE history_records ADD COLUMN worker_input_id INTEGER;
ALTER TABLE history_records ADD COLUMN worker_output_phase TEXT;
ALTER TABLE history_records ADD COLUMN worker_screenshot INTEGER NOT NULL DEFAULT 0;
CREATE INDEX worker_calls_queued ON worker_calls(worker_id,MAX(created_at,dispatch_retry_at),created_at,id) WHERE status='queued';
CREATE INDEX worker_calls_created ON worker_calls(created_at DESC,id DESC);
CREATE INDEX worker_calls_status_created ON worker_calls(status,created_at DESC,id DESC);
CREATE INDEX worker_calls_worker_created ON worker_calls(worker_id,created_at DESC,id DESC);
"#,
    )?;
    check_user_foreign_keys(c)
}

/// Adds the terminal `cancelled` status to `worker_calls`. SQLite cannot alter a
/// CHECK constraint in place, so the table is rebuilt once, preserving columns
/// and indexes.
pub(super) fn migrate_cancelled(c: &Connection) -> Result<(), ApiError> {
    let sql: String = c.query_row(
        "SELECT sql FROM sqlite_schema WHERE name='worker_calls'",
        [],
        |r| r.get(0),
    )?;
    if !sql.contains("'cancelled'") {
        let columns = {
            let mut q = c.prepare("PRAGMA table_info(worker_calls)")?;
            q.query_map([], |r| r.get::<_, String>(1))?
                .collect::<rusqlite::Result<Vec<_>>>()?
                .join(",")
        };
        let indexes = {
            let mut q = c.prepare("SELECT sql FROM sqlite_schema WHERE type='index' AND tbl_name='worker_calls' AND sql IS NOT NULL")?;
            q.query_map([], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?
        };
        let rebuilt = sql
            .replacen("worker_calls", "worker_calls_cancelled", 1)
            .replace(
                "status IN ('queued','delivered','completed','failed')",
                "status IN ('queued','delivered','cancelled','completed','failed')",
            );
        // INVARIANT: the deployed CHECK is exactly known. A silent miss would
        // keep the old constraint and reject later 'cancelled' rows.
        if rebuilt == sql {
            return Err(ApiError::internal("worker_calls status CHECK not found"));
        }
        c.execute_batch(&rebuilt)?;
        c.execute_batch(&format!(
            "INSERT INTO worker_calls_cancelled({columns}) SELECT {columns} FROM worker_calls; DROP TABLE worker_calls; ALTER TABLE worker_calls_cancelled RENAME TO worker_calls;"
        ))?;
        for sql in indexes {
            c.execute_batch(&sql)?;
        }
        check_user_foreign_keys(c)?;
    }
    c.execute_batch(
        "CREATE INDEX IF NOT EXISTS worker_calls_cancel_notice ON worker_calls(completed_at,id) WHERE status='cancelled' AND cancel_notified_at IS NULL;",
    )?;
    Ok(())
}

/// Schema 81: retires cross-user Worker sharing without scanning or rebuilding
/// `worker_calls` or `history_records`. Deletes historical foreign-origin calls
/// while `worker_calls_foreign_origin` (`WHERE caller_user_id IS NOT NULL`) is
/// still present, then drops the sharing tables and indexes.
pub(super) fn retire_worker_sharing(c: &Connection) -> Result<(), ApiError> {
    let has_caller: bool = c.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('worker_calls') WHERE name='caller_user_id')",
        [],
        |r| r.get(0),
    )?;
    if has_caller {
        let has_dirty: bool = c.query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE type='table' AND name='stats_dirty_hour')",
            [],
            |r| r.get(0),
        )?;
        if has_dirty {
            let timestamps: Vec<i64> = {
                let mut q = c.prepare(
                    "SELECT DISTINCT (created_at / 3600) * 3600
                       FROM worker_calls
                      WHERE caller_user_id IS NOT NULL",
                )?;
                q.query_map([], |r| r.get(0))?
                    .collect::<rusqlite::Result<Vec<_>>>()?
            };
            for ts in timestamps {
                stats::mark_dirty(c, ts)?;
            }
        }
        c.execute(
            "DELETE FROM worker_calls WHERE caller_user_id IS NOT NULL",
            [],
        )?;
    }
    c.execute_batch(
        "DROP INDEX IF EXISTS worker_calls_foreign_origin;
         DROP INDEX IF EXISTS worker_calls_pending_output;
         DROP INDEX IF EXISTS history_shared_intent_thread;
         DROP INDEX IF EXISTS history_worker_origin;
         DROP INDEX IF EXISTS history_worker_intent;
         DROP INDEX IF EXISTS worker_grants_unsynced;
         DROP TABLE IF EXISTS worker_grants;
         DROP TABLE IF EXISTS shared_workers;",
    )?;
    Ok(())
}

fn require_worker(c: &Connection, worker: &str) -> Result<(), ApiError> {
    let exists: bool = c.query_row(
        "SELECT EXISTS(SELECT 1 FROM workers WHERE id=? AND deleted_at IS NULL)",
        [worker],
        |r| r.get(0),
    )?;
    if !exists {
        return Err(ApiError::not_found("Worker not found"));
    }
    Ok(())
}

fn views(c: &Connection) -> Result<Vec<WorkerView>, ApiError> {
    let mut q = c.prepare("SELECT id,label,created_at,last_seen_at,CASE WHEN last_seen_at>=? THEN 'online' ELSE 'offline' END,resource_json,version,boot_id,upgrade_version,upgrade_status,upgrade_error,platform,kind,exe_address FROM workers WHERE deleted_at IS NULL ORDER BY created_at DESC")?;
    let rows = q
        .query_map([now() - WORKER_ONLINE_SECONDS], |r| {
            let kind: String = r.get(12)?;
            let exe = kind == "exe";
            Ok(WorkerView {
                id: r.get(0)?,
                label: r.get(1)?,
                created_at: r.get(2)?,
                last_seen_at: r.get(3)?,
                status: r.get(4)?,
                resource: r
                    .get::<_, Option<String>>(5)?
                    .and_then(|v| serde_json::from_str(&v).ok()),
                version: r.get(6)?,
                // An eXe device runs its own binary on its own schedule: it
                // upgrades itself rather than taking Cybion Worker upgrades.
                can_upgrade: !exe && r.get::<_, Option<String>>(7)?.is_some(),
                upgrade_target: if exe {
                    None
                } else {
                    Some(worker_protocol::recommended_version_for(
                        r.get::<_, Option<String>>(11)?.as_deref(),
                    ))
                },
                upgrade: if exe {
                    None
                } else {
                    worker_protocol::upgrade_view(r)?
                },
                kind,
                address: r.get(13)?,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

pub(super) async fn list_workers(
    State(state): State<AppState>,
    axum::Extension(identity): axum::Extension<Caller>,
) -> Result<Json<Vec<WorkerView>>, ApiError> {
    user_db(&state, &identity.user, true, |c| views(c))
        .await
        .map(Json)
}

pub(super) async fn read_worker(
    State(state): State<AppState>,
    axum::Extension(identity): axum::Extension<Caller>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<WorkerView>, ApiError> {
    user_db(&state, &identity.user, false, move |c| {
        views(c)?
            .into_iter()
            .find(|w| w.id == id)
            .ok_or_else(|| ApiError::not_found("Worker not found"))
    })
    .await
    .map(Json)
}

pub(super) async fn update_worker(
    State(state): State<AppState>,
    axum::Extension(identity): axum::Extension<Caller>,
    AxumPath(id): AxumPath<String>,
    Json(input): Json<UpdateWorkerInput>,
) -> Result<Json<WorkerView>, ApiError> {
    let label = label(&input.label, "label", 80)?;
    user_db(&state, &identity.user, false, move |c| {
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        require_worker(&tx, &id)?;
        tx.execute("UPDATE workers SET label=? WHERE id=?", params![label, id])?;
        tx.commit()?;
        views(c)?
            .into_iter()
            .find(|v| v.id == id)
            .ok_or_else(|| ApiError::not_found("Worker not found"))
    })
    .await
    .map(Json)
}

pub(super) async fn delete_worker(
    State(state): State<AppState>,
    axum::Extension(identity): axum::Extension<Caller>,
    AxumPath(id): AxumPath<String>,
) -> Result<StatusCode, ApiError> {
    let _lock = state.worker_pairing_lock.lock().await;
    worker_onboarding::revoke_pairing(&state, &identity.user.id, &id).await?;
    user_db(&state, &identity.user, false, move |c| {
        let tx = c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        require_worker(&tx, &id)?;
        tx.execute(
            "UPDATE workers SET deleted_at=?,status='offline' WHERE id=?",
            params![now(), id],
        )?;
        tx.execute(
            "UPDATE worker_calls SET status='cancelled',error='Worker deleted',completed_at=? WHERE worker_id=? AND status='queued'",
            params![now(), id],
        )?;
        tx.commit()?;
        Ok(())
    })
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

fn audit_row(r: &rusqlite::Row<'_>) -> rusqlite::Result<WorkerCallAuditView> {
    Ok(WorkerCallAuditView {
        id: r.get(0)?,
        worker_id: r.get(1)?,
        worker_label: r.get(2)?,
        worker_hostname: r.get(3)?,
        worker_version: r.get(4)?,
        worker_resource: r
            .get::<_, Option<String>>(5)?
            .and_then(|s| serde_json::from_str(&s).ok()),
        thread_id: r.get(6)?,
        thread_title: r.get(7)?,
        input_record_id: r.get(8)?,
        name: r.get(9)?,
        arguments: r
            .get::<_, Option<String>>(10)?
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or(Value::Null),
        status: r.get(11)?,
        result: r
            .get::<_, Option<String>>(12)?
            .and_then(|s| serde_json::from_str(&s).ok()),
        error: r.get(13)?,
        created_at: r.get(14)?,
        started_at: r.get(15)?,
        completed_at: r.get(16)?,
        received_at: r.get(17)?,
        has_details: true,
    })
}

fn audit_select(detail: bool) -> String {
    let (resource, args, result) = if detail {
        (
            "c.worker_resource_json",
            "c.arguments_json",
            "c.result_json",
        )
    } else {
        ("NULL", "NULL", "NULL")
    };
    let error = if detail {
        "c.error"
    } else {
        "substr(c.error,1,1024)"
    };
    format!(
        "SELECT c.id,c.worker_id,c.worker_label,c.worker_hostname,c.worker_version,{resource},c.thread_id,COALESCE(t.title,''),c.input_record_id,c.name,{args},c.status,{result},{error},c.created_at,c.started_at,c.completed_at,c.received_at FROM worker_calls c LEFT JOIN threads t ON t.id=c.thread_id"
    )
}

pub(super) async fn worker_call_audits(
    State(state): State<AppState>,
    axum::Extension(identity): axum::Extension<Caller>,
    Query(query): Query<WorkerCallAuditQuery>,
) -> Result<Json<WorkerCallAuditPage>, ApiError> {
    user_db(&state, &identity.user, true, move |c| audit_page(c, query))
        .await
        .map(Json)
}

fn audit_page(
    c: &Connection,
    query: WorkerCallAuditQuery,
) -> Result<WorkerCallAuditPage, ApiError> {
    let page = query.page.unwrap_or(1).max(1);
    let page_size = query.page_size.unwrap_or(20).clamp(1, 100);
    let mut values: Vec<rusqlite::types::Value> = Vec::new();
    let mut filters = Vec::new();
    for (column, value) in [
        ("status", query.status),
        ("worker_id", query.worker_id),
        ("thread_id", query.thread_id),
    ] {
        if let Some(value) = value.filter(|s| !s.trim().is_empty()) {
            if column == "status"
                && !matches!(
                    value.as_str(),
                    "queued" | "delivered" | "cancelled" | "completed" | "failed"
                )
            {
                return Err(ApiError::bad_request("invalid Worker call status"));
            }
            values.push(value.into());
            filters.push(format!("c.{column}=?{}", values.len()));
        }
    }
    let filter = if filters.is_empty() {
        String::new()
    } else {
        format!(" WHERE {}", filters.join(" AND "))
    };
    let total = c.query_row(
        &format!("SELECT COUNT(*) FROM worker_calls c{filter}"),
        rusqlite::params_from_iter(&values),
        |r| r.get(0),
    )?;
    let select = format!(
        "{}{filter} ORDER BY c.created_at DESC,c.id DESC LIMIT ?{} OFFSET ?{}",
        audit_select(false),
        values.len() + 1,
        values.len() + 2
    );
    values.push((page_size as i64).into());
    values.push(((page - 1).saturating_mul(page_size).min(i64::MAX as usize) as i64).into());
    let mut q = c.prepare(&select)?;
    let items = q
        .query_map(rusqlite::params_from_iter(&values), audit_row)?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(WorkerCallAuditPage {
        items,
        total,
        page,
        page_size,
    })
}

pub(super) async fn call_detail(
    State(state): State<AppState>,
    axum::Extension(identity): axum::Extension<Caller>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<WorkerCallAuditView>, ApiError> {
    user_db(&state, &identity.user, false, move |c| {
        c.query_row(
            &format!("{} WHERE c.id=?1", audit_select(true)),
            [id],
            audit_row,
        )
        .optional()?
        .ok_or_else(|| ApiError::not_found("Worker call not found"))
    })
    .await
    .map(Json)
}

fn current(c: &Connection, thread: &str, input: Option<i64>) -> Result<bool, ApiError> {
    let Some(input) = input else {
        return Ok(false);
    };
    let running: bool = c.query_row(
        "SELECT EXISTS(SELECT 1 FROM threads WHERE id=? AND status='running')",
        [thread],
        |r| r.get(0),
    )?;
    Ok(running && latest_request_record_id(c, thread)? == Some(input))
}

/// Checks whether a queued or unacknowledged call is still active before
/// dispatch. Cancels calls whose device was deleted or whose Thread turn moved
/// on; machine runs depend only on their device.
pub(super) fn gate(c: &Connection, id: &str) -> Result<bool, ApiError> {
    let (worker, thread, input, machine): (String, String, Option<i64>, Option<String>) = c
        .query_row(
            "SELECT worker_id,thread_id,input_record_id,machine_id FROM worker_calls WHERE id=?",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
        )?;
    let exists: bool = c.query_row(
        "SELECT EXISTS(SELECT 1 FROM workers WHERE id=? AND deleted_at IS NULL)",
        [worker],
        |r| r.get(0),
    )?;
    let active = if machine.is_some() {
        exists
    } else {
        exists && current(c, &thread, input)?
    };
    if !active {
        c.execute(
            "UPDATE worker_calls SET status='cancelled',error='Worker or caller request is no longer active',completed_at=? WHERE id=? AND status IN ('queued','delivered')",
            params![now(), id],
        )?;
    }
    Ok(active)
}

/// Cancels calls nobody can dispatch or wait for any more: queued calls and
/// delivered calls the Worker never acknowledged whose request is no longer
/// active. `gate` owns that decision so the sweep and dispatch paths agree.
pub(super) fn cancel_stale(c: &Connection) -> Result<(), ApiError> {
    let ids = {
        let mut q = c.prepare(
            "SELECT id FROM worker_calls WHERE status='queued' OR (status='delivered' AND received_at IS NULL) ORDER BY created_at,id LIMIT ?",
        )?;
        q.query_map([BATCH], |r| r.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    for id in ids {
        gate(c, &id)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests;
