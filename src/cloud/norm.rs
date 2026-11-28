//! Running an account on Norm instead of the hosted NormAI gateway.
//!
//! The two gateways answer the same consumption surface, so "using Norm" is not a
//! second code path through inference: it is one upstream row pointed at
//! `https://norm.ntnl.io/v1` holding a Norm consumer key. Everything that reads an
//! upstream — Responses streaming, image generation, web search, audio
//! transcription, request-cost settlement — keeps working unchanged.
//!
//! What is genuinely different is who issues the key. NormAI's credential is
//! minted by the controller with the user's browser session (`normai.rs`); a Norm
//! key is created on `norm.ntnl.io` by the user and pasted here, because Norm's
//! management surface authenticates each request with a browser-held Ed25519 key
//! and the controller holds no such key. So this module stores what the user
//! pasted and never calls Norm on its own.
//!
//! One row, one meaning: the `Norm` upstream is the record of "this account runs
//! on Norm". Its presence is the switch, so there is no second flag to keep in
//! step with it, and removing the row is the whole undo.

use super::upstreams::Upstream;
use super::*;

/// The Norm gateway's base URL. Threads reach `{BASE}/responses`.
const NORM_API_URL: &str = "https://norm.ntnl.io/v1";
/// The row that records "this account runs on Norm". NormAI's own row is named
/// `NormAI`; the two are never confused because they live on different hosts.
const NORM_UPSTREAM_NAME: &str = "Norm";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SwitchInput {
    /// The Norm consumer key created on norm.ntnl.io. An empty string is how the
    /// settings page hands the account back to NormAI, so the field itself is
    /// required: a body that forgot it must not read as "switch back".
    pub(super) api_key: String,
}

/// What the settings page renders: whether the account runs on Norm, and the
/// endpoint its Threads use when it does.
#[derive(Debug, Serialize)]
pub(super) struct NormView {
    pub(super) configured: bool,
    pub(super) base_url: String,
}

/// Whether this account runs on Norm. Read by the settings page and by the
/// automatic NormAI connect, which must not mint a credential it would ignore.
///
/// A user whose database was never created owns no upstreams, so it cannot be
/// running on Norm. Opening that file read-only answers an error rather than an
/// empty list — and it is not this function's error to report: it runs on every
/// workspace load, since that load calls the automatic NormAI connect.
pub(super) async fn configured(state: &AppState, user: &User) -> Result<bool, ApiError> {
    if !user.path.exists() {
        return Ok(false);
    }
    Ok(norm_row(state, user).await?.is_some())
}

pub(super) async fn read(
    State(state): State<AppState>,
    axum::Extension(identity): axum::Extension<Caller>,
) -> Result<Json<NormView>, ApiError> {
    Ok(Json(NormView {
        configured: configured(&state, &identity.user).await?,
        base_url: NORM_API_URL.to_owned(),
    }))
}

/// Stores the pasted key as the account's Norm upstream and moves the Threads
/// that were running on NormAI over to it; an empty key hands the account back.
pub(super) async fn update(
    State(state): State<AppState>,
    axum::Extension(identity): axum::Extension<Caller>,
    Json(input): Json<SwitchInput>,
) -> Result<Json<NormView>, ApiError> {
    let _guard = lock_integrations(&state, format!("norm:{}", identity.user.id)).await;
    let api_key = upstreams::validate_api_key(input.api_key)?;
    if api_key.is_empty() {
        clear(&state, &identity.user).await?;
        return Ok(Json(NormView {
            configured: false,
            base_url: NORM_API_URL.to_owned(),
        }));
    }
    save(&state, &identity.user, api_key).await?;
    Ok(Json(NormView {
        configured: true,
        base_url: NORM_API_URL.to_owned(),
    }))
}

async fn norm_row(state: &AppState, user: &User) -> Result<Option<Upstream>, ApiError> {
    user_db(state, user, false, |connection| {
        Ok(upstreams::load_all(connection)?.into_iter().find(is_norm))
    })
    .await
}

/// Writes (or rewrites) the Norm row and moves every Thread that was running on
/// NormAI over to it.
///
/// Those Threads are the ones running on the account default nobody picked by
/// hand, and leaving them behind is exactly the split this switch exists to
/// remove: the user pasted a key so that *the account* stops paying through
/// NormAI. Threads pointed at some other upstream are untouched — an explicit
/// choice outranks the account-wide switch.
async fn save(state: &AppState, user: &User, api_key: String) -> Result<(), ApiError> {
    user_db(state, user, true, move |connection| {
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let upstreams = upstreams::load_all(&transaction)?;
        let previous_normai = upstreams
            .iter()
            .find(|upstream| normai::is_normai(upstream))
            .map(|upstream| upstream.id.clone());
        let id = write_norm_row(&transaction, api_key)?;
        // Threads with no endpoint at all are new users who have not run yet;
        // they follow the same account default.
        bind_in(&transaction, &id, previous_normai.as_deref())?;
        transaction.execute(
            "INSERT OR IGNORE INTO thread_defaults(id,model,upstream_id,reasoning_effort,service_tier_fast,context_budget_tokens,minimal_mode) VALUES(1,?,?,?,0,?,0)",
            params![DEFAULT_MODEL, id, "medium", DEFAULT_CONTEXT_BUDGET_TOKENS],
        )?;
        bind_default_in(&transaction, &id, previous_normai.as_deref())?;
        transaction.commit()?;
        Ok(())
    })
    .await
}

/// Drops the Norm row and hands whatever it served to the NormAI row, when one
/// is still stored.
///
/// The switch itself stays local: it writes what the user pasted and nothing
/// else. In particular it does not call NormAI — a settings page action must not
/// fail because another gateway is unreachable today. Threads that end up with
/// no endpoint are picked up by the automatic NormAI connect on the next
/// workspace load, which binds them the same way it binds a new account.
async fn clear(state: &AppState, user: &User) -> Result<(), ApiError> {
    user_db(state, user, true, move |connection| {
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let upstreams = upstreams::load_all(&transaction)?;
        let Some(norm) = upstreams.iter().find(|upstream| is_norm(upstream)) else {
            return Ok(());
        };
        let normai = upstreams
            .iter()
            .find(|upstream| normai::is_normai(upstream))
            .map(|upstream| upstream.id.clone());
        transaction.execute(
            "UPDATE threads SET upstream_id=? WHERE upstream_id=?",
            params![normai, norm.id],
        )?;
        transaction.execute(
            "UPDATE thread_defaults SET upstream_id=? WHERE upstream_id=?",
            params![normai, norm.id],
        )?;
        transaction.execute("DELETE FROM upstreams WHERE id=?", [&norm.id])?;
        transaction.commit()?;
        Ok(())
    })
    .await
}

/// Inserts or updates the Norm row, returning its id.
fn write_norm_row(connection: &Connection, api_key: String) -> Result<String, ApiError> {
    let existing = upstreams::load_all(connection)?.into_iter().find(is_norm);
    let Some(mut upstream) = existing else {
        let upstream = Upstream {
            id: Uuid::now_v7().to_string(),
            name: NORM_UPSTREAM_NAME.to_owned(),
            base_url: NORM_API_URL.to_owned(),
            api_key,
        };
        connection.execute(
            "INSERT INTO upstreams(id,name,base_url,api_key,created_at,updated_at) VALUES(?,?,?,?,?,?)",
            params![
                upstream.id,
                upstream.name,
                upstream.base_url,
                upstream.api_key,
                now(),
                now()
            ],
        )?;
        return Ok(upstream.id);
    };
    upstream.api_key = api_key;
    connection.execute(
        "UPDATE upstreams SET api_key=?,base_url=?,updated_at=? WHERE id=?",
        params![upstream.api_key, upstream.base_url, now(), upstream.id],
    )?;
    Ok(upstream.id)
}

/// Points every Thread that had no endpoint, or the NormAI one, at Norm.
fn bind_in(connection: &Connection, norm: &str, normai: Option<&str>) -> Result<(), ApiError> {
    connection.execute(
        "UPDATE threads SET upstream_id=? WHERE upstream_id IS NULL",
        [norm],
    )?;
    if let Some(normai) = normai {
        connection.execute(
            "UPDATE threads SET upstream_id=? WHERE upstream_id=?",
            params![norm, normai],
        )?;
    }
    Ok(())
}

/// The new-Thread default follows the same rule: only a default that was never
/// chosen, or that still names NormAI, moves.
fn bind_default_in(
    connection: &Connection,
    norm: &str,
    normai: Option<&str>,
) -> Result<(), ApiError> {
    connection.execute(
        "UPDATE thread_defaults SET upstream_id=? WHERE id=1 AND upstream_id IS NULL",
        [norm],
    )?;
    if let Some(normai) = normai {
        connection.execute(
            "UPDATE thread_defaults SET upstream_id=? WHERE id=1 AND upstream_id=?",
            params![norm, normai],
        )?;
    }
    Ok(())
}

pub(super) fn is_norm(upstream: &Upstream) -> bool {
    url::Url::parse(&upstream.base_url)
        .map(|url| url.host_str() == Some(NORM_HOST))
        .unwrap_or(false)
}

const NORM_HOST: &str = "norm.ntnl.io";
