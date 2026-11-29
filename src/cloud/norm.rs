//! Running an account on Norm.
//!
//! Norm answers the consumption surface Cybion speaks, so "using Norm" is not a
//! second code path through inference: it is the account's one endpoint —
//! `https://norm.ntnl.io/v1` plus a Norm consumer key. Everything that calls an
//! endpoint (Responses streaming, image generation, web search, audio
//! transcription, request-cost settlement) reads that one row and keeps working
//! unchanged.
//!
//! The key is created on `norm.ntnl.io` by the user and pasted here, because
//! Norm's management surface authenticates each request with a browser-held
//! Ed25519 key and the controller holds no such key. So this module stores what
//! the user pasted and never calls Norm on its own.
//!
//! One row, one meaning: `integration_settings.norm_api_key` is the record of
//! "this account runs on Norm". A non-empty key is the switch, so there is no
//! second flag to keep in step with it, and clearing the key is the whole undo.

use super::upstreams::Upstream;
use super::*;

/// The Norm gateway's base URL. Threads reach `{BASE}/responses`.
const NORM_API_URL: &str = "https://norm.ntnl.io/v1";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct SwitchInput {
    /// The Norm consumer key created on norm.ntnl.io. An empty string is how the
    /// settings page stops using Norm, so the field itself is required: a body
    /// that forgot it must not read as "stop".
    pub(super) api_key: String,
}

/// What the settings page renders: whether the account runs on Norm, and the
/// endpoint its Threads use when it does.
#[derive(Debug, Serialize)]
pub(super) struct NormView {
    pub(super) configured: bool,
    pub(super) base_url: String,
}

/// The account's endpoint as it is stored, if it has one.
async fn endpoint(state: &AppState, user: &User) -> Result<Option<Upstream>, ApiError> {
    user_db(state, user, false, |connection| {
        upstreams::account(connection)
    })
    .await
}

pub(super) async fn read(
    State(state): State<AppState>,
    axum::Extension(identity): axum::Extension<Caller>,
) -> Result<Json<NormView>, ApiError> {
    let endpoint = endpoint(&state, &identity.user).await?;
    Ok(Json(NormView {
        configured: endpoint.is_some(),
        base_url: endpoint
            .map(|endpoint| endpoint.base_url)
            .unwrap_or_else(|| NORM_API_URL.to_owned()),
    }))
}

/// Stores the pasted key as the account's endpoint and moves nothing else: the
/// key is the whole record, so an empty one leaves the account with no endpoint
/// at all.
///
/// The switch itself stays local: it writes what the user pasted and nothing
/// else. A settings page action must not depend on another host being reachable
/// today. A Thread with no endpoint says so on its next turn, which is what the
/// account actually is until a key is pasted.
pub(super) async fn update(
    State(state): State<AppState>,
    axum::Extension(identity): axum::Extension<Caller>,
    Json(input): Json<SwitchInput>,
) -> Result<Json<NormView>, ApiError> {
    let _guard = lock_integrations(&state, format!("norm:{}", identity.user.id)).await;
    let api_key = upstreams::validate_api_key(input.api_key)?;
    let configured = !api_key.is_empty();
    user_db(&state, &identity.user, true, move |connection| {
        upstreams::store(connection, NORM_API_URL, &api_key)
    })
    .await?;
    Ok(Json(NormView {
        configured,
        base_url: NORM_API_URL.to_owned(),
    }))
}
