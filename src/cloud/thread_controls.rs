use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum RequestOperation {
    Inference,
    Compact,
}

pub(super) enum RequestInput {
    /// One complete Responses `input` item: a text message or a message whose
    /// content carries pasted images.
    Prompt(Value),
    Continue,
    Compact,
}

pub(super) fn latest_request_record_id(
    connection: &Connection,
    thread_id: &str,
) -> Result<Option<i64>, ApiError> {
    connection
        .query_row(
            "SELECT MAX(id) FROM history_records WHERE thread_id=?
             AND (kind='input' OR (kind='activity' AND json_extract(payload,'$.type')='thread_control'))",
            [thread_id],
            |row| row.get(0),
        )
        .map_err(Into::into)
}

pub(super) fn request_superseded(
    connection: &Connection,
    thread_id: &str,
    record_idx: i64,
) -> Result<bool, ApiError> {
    Ok(latest_request_record_id(connection, thread_id)?.is_some_and(|id| id > record_idx))
}

pub(super) fn request_context_tail(
    connection: &Connection,
    thread_id: &str,
    record_idx: i64,
) -> Result<i64, ApiError> {
    connection
        .query_row(
            &format!(
                "SELECT MAX(id) FROM history_records
                 WHERE thread_id=? AND id<=? AND {PROTOCOL_RECORDS}"
            ),
            params![thread_id, record_idx],
            |row| row.get::<_, Option<i64>>(0),
        )?
        .ok_or_else(|| ApiError::conflict("thread has no protocol history"))
}

fn control_record(connection: &Connection, thread_id: &str, action: &str) -> Result<i64, ApiError> {
    persist_history_record(
        connection,
        HistoryRecordInsert {
            thread_id,
            kind: "activity",
            payload: &json!({"type":"thread_control","action":action}),
            created_at: now(),
        },
    )
}

pub(super) fn record_request(
    connection: &mut Connection,
    data_dir: &Path,
    thread_id: &str,
    input: RequestInput,
) -> Result<(i64, RequestOperation), ApiError> {
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let thread = load_thread(&transaction, thread_id)?;
    let (record_idx, operation) = match input {
        RequestInput::Prompt(mut input) => {
            externalize_input_images(data_dir, &mut input)?;
            // Deliver initial Manuals ahead of the Thread's first input so
            // Threads created from the same preset share a cacheable prefix.
            manual_loads::append_opening_injections(&transaction, thread_id)?;
            let id = persist_history_record(
                &transaction,
                HistoryRecordInsert {
                    thread_id,
                    kind: "input",
                    payload: &input,
                    created_at: now(),
                },
            )?;
            (id, RequestOperation::Inference)
        }
        control @ (RequestInput::Continue | RequestInput::Compact) => {
            if thread.status == "running" {
                return Err(ApiError::conflict("stop the current request first"));
            }
            latest_protocol_record_id(&transaction, thread_id)?;
            let (action, operation) = if matches!(control, RequestInput::Compact) {
                ("compact", RequestOperation::Compact)
            } else {
                ("continue", RequestOperation::Inference)
            };
            let id = control_record(&transaction, thread_id, action)?;
            // Continue is the user's own action, so it unblocks the Thread the
            // same way a new input does. A Thread stopped by its budget is the
            // case that needs it: raising the limit and continuing must leave it
            // running, not blocked again the moment the turn finalizes. Compact
            // stays out of this — it spends no budget, so it is not a resume.
            if operation == RequestOperation::Inference {
                blocked::clear_on_user_action(&transaction, thread_id)?;
            }
            (id, operation)
        }
    };
    transaction.execute(
        "UPDATE threads SET status='running',retry_count=0,next_retry_at=NULL,updated_at=? WHERE id=?",
        params![now(), thread_id],
    )?;
    transaction.commit()?;
    Ok((record_idx, operation))
}

pub(super) async fn enqueue(
    state: AppState,
    user: User,
    thread_id: String,
    input: RequestInput,
) -> Result<RequestView, ApiError> {
    // INVARIANT: registration and cancellation share this lock so the durable
    // request boundary and its cancellation sender become visible together.
    let mut active = state.active_requests.lock().await;
    let queued_thread_id = thread_id.clone();
    let data_dir = state.data_dir.clone();
    let (record_idx, operation) = user_db(&state, &user, true, move |connection| {
        record_request(connection, &data_dir, &queued_thread_id, input)
    })
    .await?;
    if active
        .get(&request_key(&user, &thread_id))
        .is_some_and(|request| {
            request.record_idx == record_idx && request.cancellation.receiver_count() > 0
        })
    {
        return Ok(RequestView {
            thread_id,
            record_idx,
            status: "accepted".to_owned(),
        });
    }
    let (cancellation, receiver) = watch::channel(false);
    if let Some(previous) = active.insert(
        request_key(&user, &thread_id),
        ActiveRequest {
            record_idx,
            cancellation,
            phase: Arc::new(run_phase::PhaseCell::new()),
        },
    ) {
        let _ = previous.cancellation.send(true);
    }
    drop(active);
    tokio::spawn(process_request(
        state,
        user,
        thread_id.clone(),
        record_idx,
        operation,
        receiver,
    ));
    Ok(RequestView {
        thread_id,
        record_idx,
        status: "accepted".to_owned(),
    })
}

pub(super) async fn cancel_for(
    state: &AppState,
    user: &User,
    thread_id: String,
) -> Result<ThreadView, ApiError> {
    let mut active = state.active_requests.lock().await;
    let cancelled_thread_id = thread_id.clone();
    let thread = user_db(state, user, true, move |connection| {
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let thread = load_thread(&transaction, &cancelled_thread_id)?;
        if thread.status != "running" {
            return Ok(thread);
        }
        control_record(&transaction, &cancelled_thread_id, "cancel")?;
        transaction.execute(
            "UPDATE threads SET status='idle',updated_at=? WHERE id=?",
            params![now(), &cancelled_thread_id],
        )?;
        transaction.execute(
            "UPDATE reasoning_audits SET status='cancelled',finished_at=?,error='Cancelled by user'
             WHERE thread_id=? AND status='in_flight'",
            params![now(), &cancelled_thread_id],
        )?;
        transaction.execute(
            "UPDATE worker_calls SET status='cancelled',completed_at=?,error='Cancelled by user'
             WHERE caller_user_id IS NULL AND thread_id=? AND status IN ('queued','delivered')",
            params![now(), &cancelled_thread_id],
        )?;
        let thread = load_thread(&transaction, &cancelled_thread_id)?;
        transaction.commit()?;
        Ok(thread)
    })
    .await?;
    if let Some(request) = active.remove(&request_key(user, &thread_id)) {
        let _ = request.cancellation.send(true);
    }
    state.notify_thread_settled(user, &thread_id);
    Ok(thread)
}

pub(super) async fn cancel(
    State(state): State<AppState>,
    axum::Extension(identity): axum::Extension<Caller>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<ThreadView>, ApiError> {
    Ok(Json(
        cancel_for(&state, &identity.user, thread_id(&id)?).await?,
    ))
}

pub(super) async fn continue_thread(
    State(state): State<AppState>,
    axum::Extension(identity): axum::Extension<Caller>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<RequestView>, ApiError> {
    let id = thread_id(&id)?;
    read_thread_for(&state, &identity.user, id.clone()).await?;
    ensure_thread_upstream(&state, &identity.user, &id).await?;
    Ok(Json(
        enqueue(state, identity.user, id, RequestInput::Continue).await?,
    ))
}

pub(super) async fn compact(
    State(state): State<AppState>,
    axum::Extension(identity): axum::Extension<Caller>,
    AxumPath(id): AxumPath<String>,
) -> Result<Json<RequestView>, ApiError> {
    let id = thread_id(&id)?;
    read_thread_for(&state, &identity.user, id.clone()).await?;
    ensure_thread_upstream(&state, &identity.user, &id).await?;
    Ok(Json(
        enqueue(state, identity.user, id, RequestInput::Compact).await?,
    ))
}

pub(super) async fn compact_request(
    state: &AppState,
    user: &User,
    thread: &ThreadView,
    upstream: &Upstream,
    record_idx: i64,
    cancellation: &mut watch::Receiver<bool>,
) -> Result<(), ApiError> {
    loop {
        recovery::wait_retry(state, user, &thread.id, record_idx, cancellation).await?;
        let result = async {
            let manual = user_db(state, user, false, {
                let thread_id = thread.id.clone();
                let data_dir = state.data_dir.clone();
                move |connection| {
                    let tail = request_context_tail(connection, &thread_id, record_idx)?;
                    compile_thread_context(connection, &data_dir, &thread_id, tail)
                }
            })
            .await?;
            let surface = RequestSurface::resolve(state, user, thread).await?;
            compact_thread_context(
                state,
                user,
                thread,
                &manual,
                &surface,
                upstream,
                record_idx,
                cancellation,
            )
            .await?;
            Ok(())
        }
        .await;
        if let Err(error) = &result
            && recovery::retry(state, user, &thread.id, record_idx, error).await?
        {
            continue;
        }
        return result;
    }
}

#[cfg(test)]
#[path = "thread_controls_tests.rs"]
mod tests;
