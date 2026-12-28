use super::*;

const MAX_FAILURES: i64 = 5;

pub(super) async fn supervise(state: AppState) {
    loop {
        if let Err(error) = resume_running(&state).await {
            tracing::error!(error=%error.message,"could not recover running Threads");
        }
        tokio::time::sleep(Duration::from_secs(5)).await;
    }
}

pub(super) async fn resume_running(state: &AppState) -> Result<(), ApiError> {
    for entry in fs::read_dir(state.data_dir.join("users")).map_err(ApiError::internal)? {
        let path = entry.map_err(ApiError::internal)?.path();
        if path.extension().and_then(|e| e.to_str()) != Some("sqlite3") {
            continue;
        }
        let Some(id) = path.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        let user = user_from_id(state, id.to_owned())?;
        let owner = user.id.clone();
        let ids = user_db(state, &user, false, move |c| {
            workers::cancel_stale(c)?;
            thread_sharing::sync_grants(c, &owner)?;
            let mut q =
                c.prepare("SELECT id FROM threads WHERE status='running' ORDER BY updated_at,id")?;
            Ok(q.query_map([], |r| r.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?)
        })
        .await;
        let ids = match ids {
            Ok(ids) => ids,
            Err(error) => {
                tracing::warn!(error=%error.message,"user recovery deferred");
                continue;
            }
        };
        for id in ids {
            if let Err(error) = ensure_thread_loop(state, &user, id).await {
                tracing::warn!(error=%error.message,"Thread recovery deferred");
            }
        }
    }
    Ok(())
}

pub(super) async fn ensure_thread_loop(
    state: &AppState,
    user: &User,
    thread_id: String,
) -> Result<(), ApiError> {
    let key = request_key(user, &thread_id);
    let mut active = state.active_requests.lock().await;
    if active
        .get(&key)
        .is_some_and(|entry| entry.cancellation.receiver_count() > 0)
    {
        return Ok(());
    }
    let request=user_db(state,user,false,{
        let id=thread_id.clone();
        move |c| {
            if load_thread(c,&id)?.status!="running" {return Ok(None);}
            let idx=latest_request_record_id(c,&id)?.ok_or_else(||ApiError::internal("running Thread has no input"))?;
            let compact:bool=c.query_row("SELECT kind='activity' AND json_extract(payload,'$.action')='compact' FROM history_records WHERE id=?",[idx],|r|r.get::<_,Option<bool>>(0))?.unwrap_or(false);
            Ok(Some((idx,if compact {RequestOperation::Compact}else{RequestOperation::Inference})))
        }
    }).await?;
    let Some((idx, operation)) = request else {
        return Ok(());
    };
    let (cancellation, receiver) = watch::channel(false);
    active.insert(
        key,
        ActiveRequest {
            record_idx: idx,
            cancellation,
            phase: Arc::new(run_phase::PhaseCell::new()),
        },
    );
    drop(active);
    tokio::spawn(process_request(
        state.clone(),
        user.clone(),
        thread_id,
        idx,
        operation,
        receiver,
    ));
    Ok(())
}

/// `nudge` is the runtime instruction that hands an unfinished turn back to the
/// model. It is frozen into the request tail rather than pushed onto the items
/// afterwards, so the compiled request stays a pure function of its records.
#[cfg(test)]
pub(super) fn current_context(
    c: &mut Connection,
    data_dir: &Path,
    thread: &str,
    input: i64,
    nudge: Option<&str>,
) -> Result<CompiledThreadContext, ApiError> {
    current_context_with_reflex(c, data_dir, "", thread, input, nudge, None)
}

pub(super) fn current_context_with_reflex(
    c: &mut Connection,
    data_dir: &Path,
    user_id: &str,
    thread: &str,
    input: i64,
    nudge: Option<&str>,
    reflex: Option<&reflex_runtime::ReflexHub>,
) -> Result<CompiledThreadContext, ApiError> {
    // INVARIANT: every inference attempt compiles here, and a Thread can start
    // replaying with another (upstream, model) pair mid-run, so the barrier is
    // recorded where the switch first becomes visible to a request.
    ensure_model_switch_barrier(c, thread)?;
    if let Some(hub) = reflex {
        hub.ensure_user_initialized(c, user_id)?;
    }
    let tx = c.transaction()?;
    if latest_request_record_id(&tx, thread)? != Some(input)
        || load_thread(&tx, thread)?.status != "running"
    {
        return Err(ApiError::cancelled());
    }
    let tail = latest_protocol_record_id(&tx, thread)?;
    // Deliver every loaded Manual before the request compiles, so the copies
    // belong to the range this request replays rather than the next one. The
    // frozen tail below lands after them and ends the range.
    let tail = manual_loads::append_injections(&tx, thread, tail)?.unwrap_or(tail);
    // Non-blocking Reflex poll at turn boundary: record causal feedback
    // (`delivered` / `shadow_withheld` / `dropped_stale`) inside the same
    // transaction and inject delivered hints into the append-only tail.
    let reflex_decision = match reflex {
        Some(hub) => match hub.prepare_for_request(&tx, user_id, thread) {
            Ok(decision) => decision,
            Err(error) => {
                hub.invalidate_session(user_id, thread);
                return Err(error);
            }
        },
        None => None,
    };
    let mut persisted_reflex_record_id: Option<i64> = None;
    let delivered_hint = reflex_decision
        .as_ref()
        .and_then(|decision| decision.delivered_hint.as_ref());

    // Wrap assignment, feedback, and request_tail inside one SAVEPOINT so they
    // commit atomically or roll back completely with zero partial ledger state.
    tx.execute_batch("SAVEPOINT reflex_turn")?;
    let reflex_write_result: Result<Option<i64>, ApiError> = (|| {
        if let Some(decision) = reflex_decision.as_ref() {
            if let Some(assignment) = decision.new_assignment.as_ref()
                && let Some(record_id) = reflex_runtime::persist_assignment(&tx, assignment)?
                && assignment.root_thread_id == thread
            {
                persisted_reflex_record_id =
                    Some(persisted_reflex_record_id.map_or(record_id, |prev| prev.max(record_id)));
            }
            if !decision.feedback.is_empty()
                && let Some(last_id) = reflex_runtime::persist_feedback(
                    &tx,
                    thread,
                    &decision.root_thread_id,
                    decision.experiment_arm_label,
                    &decision.pack_id,
                    &decision.pack_hash,
                    &decision.feedback,
                )?
            {
                persisted_reflex_record_id =
                    Some(persisted_reflex_record_id.map_or(last_id, |prev| prev.max(last_id)));
            }
        }
        let appended = request_tail::append_with_reflex(&tx, thread, nudge, delivered_hint)?;
        if delivered_hint.is_some() && appended.is_none() {
            return Err(ApiError::internal(
                "delivered reflex hint was not frozen into request_tail",
            ));
        }
        Ok(appended)
    })();
    let tail = match reflex_write_result {
        Ok(appended) => {
            tx.execute_batch("RELEASE SAVEPOINT reflex_turn")?;
            appended.unwrap_or(tail)
        }
        Err(error) => {
            let _ = tx
                .execute_batch("ROLLBACK TO SAVEPOINT reflex_turn; RELEASE SAVEPOINT reflex_turn");
            if let Some(hub) = reflex {
                hub.invalidate_session(user_id, thread);
            }
            return Err(error);
        }
    };
    let manual = match compile_thread_context(&tx, data_dir, thread, tail) {
        Ok(manual) => manual,
        Err(error) => {
            if let Some(hub) = reflex {
                hub.invalidate_session(user_id, thread);
            }
            return Err(error);
        }
    };
    if let Err(error) = tx.commit() {
        if let Some(hub) = reflex {
            hub.invalidate_session(user_id, thread);
        }
        return Err(error.into());
    }
    if let (Some(hub), Some(decision)) = (reflex, reflex_decision.as_ref()) {
        hub.commit_decision(user_id, thread, decision, persisted_reflex_record_id);
    }
    Ok(manual)
}

pub(super) async fn wait_retry(
    state: &AppState,
    user: &User,
    thread: &str,
    input: i64,
    cancellation: &mut watch::Receiver<bool>,
) -> Result<(), ApiError> {
    state.set_phase(user, thread, input, Phase::Kernel).await;
    let id = thread.to_owned();
    let at: Option<i64> = user_db(state, user, false, move |c| {
        if request_superseded(c, &id, input)? {
            return Err(ApiError::cancelled());
        }
        Ok(
            c.query_row("SELECT next_retry_at FROM threads WHERE id=?", [id], |r| {
                r.get(0)
            })?,
        )
    })
    .await?;
    if let Some(at) = at
        && at > now()
    {
        tokio::select! {
            _=tokio::time::sleep(Duration::from_secs((at-now()).max(0) as u64))=>{},
            _=cancellation.changed()=>return Err(ApiError::cancelled()),
        }
    }
    if *cancellation.borrow() {
        return Err(ApiError::cancelled());
    }
    Ok(())
}

/// Seconds still ahead of a `delay_seconds` call whose countdown started when
/// its record was committed. A wait that already elapsed during downtime is
/// over, not renewed.
fn remaining_wait(committed_at: i64, seconds: u64, at: i64) -> u64 {
    let deadline = committed_at.saturating_add(seconds.min(i64::MAX as u64) as i64);
    deadline.saturating_sub(at).max(0) as u64
}

pub(super) async fn wait_seconds(
    seconds: u64,
    cancellation: &mut watch::Receiver<bool>,
) -> Result<(), ApiError> {
    if *cancellation.borrow() {
        return Err(ApiError::cancelled());
    }
    tokio::select! {
        _ = tokio::time::sleep(Duration::from_secs(seconds)) => Ok(()),
        _ = cancellation.changed() => Err(ApiError::cancelled()),
    }
}

pub(super) async fn retry(
    state: &AppState,
    user: &User,
    thread: &str,
    input: i64,
    error: &ApiError,
) -> Result<bool, ApiError> {
    let retry_after_ms = match &error.kind {
        ApiErrorKind::Transient { retry_after_ms } => *retry_after_ms,
        _ => return Ok(false),
    };
    let id = thread.to_owned();
    let message = error.message.clone();
    let should_retry = user_db(state,user,false,move |c|{
        let tx=c.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if request_superseded(&tx,&id,input)? || load_thread(&tx,&id)?.status!="running" {return Err(ApiError::cancelled());}
        let failures:i64=tx.query_row("SELECT retry_count FROM threads WHERE id=?",[&id],|r|r.get(0))?;
        let failures=failures+1;
        let base=(1_u64<<((failures-1).min(5) as u32)).min(30);
        let seconds=retry_after_ms.map(|ms|ms.saturating_add(999)/1000).unwrap_or(base + u64::from(Uuid::new_v4().as_bytes()[0])%2);
        let at=now().saturating_add(seconds.min(i64::MAX as u64) as i64);
        tx.execute("UPDATE threads SET retry_count=?,next_retry_at=?,status=CASE WHEN ?>=5 THEN 'failed' ELSE status END WHERE id=?",params![failures,at,failures,id])?;
        if failures<MAX_FAILURES {
            persist_history_record(&tx,HistoryRecordInsert{thread_id:&id,kind:"activity",payload:&json!({"role":"system","content":format!("Transient error; retry {failures}/{} scheduled: {message}",MAX_FAILURES-1),"next_retry_at":at}),created_at:now()})?;
        }
        tx.commit()?;Ok(failures<MAX_FAILURES)
    }).await?;
    if !should_retry {
        state.notify_thread_settled(user, thread);
    }
    Ok(should_retry)
}

/// Settles every committed call a restart or a stale tail left unanswered.
/// `true` reports that one of them asked for a checkpoint, because the request
/// is answered here and only the caller can still honour it.
pub(super) async fn settle_tools(
    state: &AppState,
    user: &User,
    thread: &ThreadView,
    input: i64,
    cancellation: &mut watch::Receiver<bool>,
) -> Result<bool, ApiError> {
    let mut checkpoint_requested = false;
    let id = thread.id.clone();
    // INVARIANT: a delayed call counts down from the record that committed it,
    // so a restart in the middle of the wait keeps waiting only what is left.
    let pending=user_db(state,user,false,move |c| {
        if request_superseded(c,&id,input)? {return Err(ApiError::cancelled());}
        let mut q=c.prepare("SELECT h.payload,h.created_at FROM history_records h WHERE h.thread_id=? AND h.id>? AND h.kind='response_output' AND json_extract(h.payload,'$.type') IN ('function_call','custom_tool_call','tool_search_call') AND NOT EXISTS(SELECT 1 FROM history_records o WHERE o.thread_id=h.thread_id AND o.id>h.id AND o.kind='tool_output' AND json_extract(o.payload,'$.call_id')=json_extract(h.payload,'$.call_id')) ORDER BY h.id")?;
        Ok(q.query_map(params![id,input],|r|Ok((r.get::<_,String>(0)?,r.get::<_,i64>(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()?)
    }).await?;
    let mut deferred = Vec::new();
    let mut workers = Vec::new();
    for (item, committed_at) in pending {
        state
            .set_phase(user, &thread.id, input, Phase::Kernel)
            .await;
        if *cancellation.borrow() {
            return Err(ApiError::cancelled());
        }
        let item =
            ResponseItem::from_value(serde_json::from_str(&item).map_err(ApiError::internal)?)
                .map_err(ApiError::internal)?;
        match start_response_tool(state, user, thread, input, &item).await? {
            Some(PendingToolCall::ControllerDeferred(call)) => deferred.push(call),
            Some(
                call @ (PendingToolCall::Worker { .. } | PendingToolCall::WorkerDelayed { .. }),
            ) => {
                workers.push((call, committed_at));
            }
            Some(PendingToolCall::Compact(_)) => checkpoint_requested = true,
            Some(PendingToolCall::Answered(_)) | None => {}
        }
    }
    if !deferred.is_empty() {
        state
            .set_phase(user, &thread.id, input, Phase::Kernel)
            .await;
        let results = futures_util::future::join_all(deferred.into_iter().map(|call| {
            let mut cancel = cancellation.clone();
            async move {
                run_deferred_controller_tool(state, user, thread, input, call, &mut cancel).await
            }
        }))
        .await;
        let mut first_error = None;
        for result in results {
            if let Err(error) = result {
                if error.is_cancelled() {
                    return Err(error);
                }
                if first_error.is_none() {
                    first_error = Some(error);
                }
            }
        }
        if let Some(error) = first_error {
            return Err(error);
        }
    }
    for (call, committed_at) in workers {
        state
            .set_phase(user, &thread.id, input, Phase::Kernel)
            .await;
        if *cancellation.borrow() {
            return Err(ApiError::cancelled());
        }
        match call {
            PendingToolCall::Worker {
                id,
                call_id,
                output_type,
            } => {
                state
                    .set_phase(user, &thread.id, input, Phase::Device)
                    .await;
                let (result, output_id) =
                    wait_worker_result(state, user, &id, cancellation).await?;
                if output_id.is_none() {
                    append_tool_output_item(
                        state,
                        user,
                        thread,
                        input,
                        &json!({"type":output_type,"call_id":call_id,"output":result.to_string()}),
                    )
                    .await?;
                }
            }
            PendingToolCall::WorkerDelayed {
                worker_id,
                name,
                arguments,
                call_id,
                output_type,
                seconds,
            } => {
                wait_seconds(remaining_wait(committed_at, seconds, now()), cancellation).await?;
                let id = match enqueue_worker_call(
                    state,
                    user,
                    &worker_id,
                    &thread.id,
                    input,
                    call_id.clone(),
                    output_type.clone(),
                    name,
                    arguments,
                )
                .await
                {
                    Ok(id) => id,
                    // Validation and unavailable-Worker errors are answered to
                    // the model; storage failures still abort the turn.
                    Err(error) if error.status.is_client_error() && !error.is_cancelled() => {
                        let output = json!({"type":output_type, "call_id":call_id, "output":json!({"error":error.message}).to_string()});
                        append_tool_output_item(state, user, thread, input, &output).await?;
                        continue;
                    }
                    Err(error) => return Err(error),
                };
                state
                    .set_phase(user, &thread.id, input, Phase::Device)
                    .await;
                let (result, output_id) =
                    wait_worker_result(state, user, &id, cancellation).await?;
                if output_id.is_none() {
                    append_tool_output_item(
                        state,
                        user,
                        thread,
                        input,
                        &json!({"type":output_type,"call_id":call_id,"output":result.to_string()}),
                    )
                    .await?;
                }
            }
            _ => {}
        }
    }
    Ok(checkpoint_requested)
}

pub(super) fn retry_after(headers: &HeaderMap) -> Option<u64> {
    let raw = headers.get("retry-after")?.to_str().ok()?;
    if let Ok(seconds) = raw.parse::<u64>() {
        return Some(seconds.saturating_mul(1000));
    }
    let date = chrono::DateTime::parse_from_rfc2822(raw).ok()?;
    Some((date.timestamp() - now()).max(0) as u64 * 1000)
}

#[cfg(test)]
mod tests;
