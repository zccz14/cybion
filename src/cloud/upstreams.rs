use super::*;

/// The account's one inference endpoint: the Norm consumer key the user pasted
/// in Personal settings, and the base URL Cybion calls with it.
///
/// There is exactly one endpoint per account, so `id` and `name` are derived
/// from its host instead of stored — they exist only because the model catalog
/// and the audit trail have to name what served a call. Nothing selects between
/// endpoints any more, and there is no table to add one to.
#[derive(Clone, Debug)]
pub(super) struct Upstream {
    pub(super) name: String,
    pub(super) base_url: String,
    pub(super) api_key: String,
}

#[derive(Debug, Serialize)]
pub(super) struct UpstreamModelsView {
    pub(super) upstreams: Vec<UpstreamCatalogView>,
}

#[derive(Debug, Serialize)]
pub(super) struct UpstreamCatalogView {
    pub(super) name: String,
    pub(super) models: Vec<String>,
    pub(super) error: Option<String>,
}

#[derive(Deserialize)]
struct ModelCatalog {
    data: Vec<ModelEntry>,
}

#[derive(Deserialize)]
struct ModelEntry {
    id: String,
}

/// Reads the account's endpoint, or nothing when no key has been pasted yet.
///
/// Every caller turns "no endpoint" into the same conflict telling the user to
/// paste a Norm consumer key, so that case is answered once, here.
pub(super) fn account(connection: &Connection) -> Result<Option<Upstream>, ApiError> {
    let row: Option<(String, String)> = connection
        .query_row(
            "SELECT norm_base_url,norm_api_key FROM integration_settings WHERE id=1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let Some((base_url, api_key)) = row else {
        return Ok(None);
    };
    let api_key = api_key.trim().to_owned();
    if api_key.is_empty() {
        return Ok(None);
    }
    let name = host_of(&base_url);
    Ok(Some(Upstream {
        name,
        base_url,
        api_key,
    }))
}

/// The endpoint as a one-element list, which is what the model catalog and the
/// search-source catalog are built from.
pub(super) fn load_all(connection: &Connection) -> Result<Vec<Upstream>, ApiError> {
    Ok(account(connection)?.into_iter().collect())
}

/// Whether the account has an endpoint at all.
pub(super) fn has_account(connection: &Connection) -> Result<bool, ApiError> {
    Ok(account(connection)?.is_some())
}

/// Stores the endpoint the account runs on. An empty key is how the account
/// stops having one.
pub(super) fn store(
    connection: &Connection,
    base_url: &str,
    api_key: &str,
) -> Result<(), ApiError> {
    // `norm_base_url_changed_at` moves only when the address really changes: the
    // replay barrier reads it to tell a call served by the old host from one
    // served by the new one. Rotating the key leaves it alone.
    connection.execute(
        "INSERT INTO integration_settings(id,norm_base_url,norm_api_key,updated_at) VALUES(1,?,?,?)
         ON CONFLICT(id) DO UPDATE SET
           norm_base_url_changed_at = CASE WHEN excluded.norm_base_url <> integration_settings.norm_base_url
                                           THEN excluded.updated_at
                                           ELSE integration_settings.norm_base_url_changed_at END,
           norm_base_url = excluded.norm_base_url,
           norm_api_key = excluded.norm_api_key,
           updated_at = excluded.updated_at",
        params![base_url, api_key, now()],
    )?;
    Ok(())
}

fn host_of(base_url: &str) -> String {
    url::Url::parse(base_url)
        .ok()
        .and_then(|url| url.host_str().map(str::to_owned))
        .unwrap_or_else(|| "norm".to_owned())
}

pub(super) fn validate_api_key(value: String) -> Result<String, ApiError> {
    let value = value.trim().to_owned();
    if value.len() > 4096 || value.chars().any(char::is_control) {
        return Err(ApiError::bad_request(
            "api_key must contain at most 4096 visible characters",
        ));
    }
    Ok(value)
}

#[derive(Deserialize)]
pub(super) struct ModelsQuery {
    /// `image` narrows every upstream catalog to its image generation models,
    /// `sst` to its speech-to-text models. Readers must keep this list in step
    /// with the kinds the console asks for: a kind missing here is a 400, and
    /// the picker behind it silently offers nothing (`?kind=sst` was rejected
    /// this way, so audio input could not name a transcription model on any
    /// upstream that had one).
    pub(super) kind: Option<String>,
}

pub(super) async fn models(
    State(state): State<AppState>,
    axum::Extension(identity): axum::Extension<Caller>,
    Query(query): Query<ModelsQuery>,
) -> Result<Json<UpstreamModelsView>, ApiError> {
    let kind = match query.kind.as_deref().unwrap_or_default() {
        "" => None,
        "image" => Some("image"),
        "sst" => Some("sst"),
        kind => return Err(ApiError::bad_request(format!("unknown model kind: {kind}"))),
    };
    let upstreams = user_db(&state, &identity.user, true, |connection| {
        load_all(connection)
    })
    .await?;
    // ASSUMPTION: a failing upstream only fails its own catalog group; the
    // browser shows the error next to that upstream and keeps offering the
    // models of every healthy upstream.
    let catalogs = futures_util::future::join_all(upstreams.iter().map(|upstream| {
        let state = state.clone();
        async move {
            // INVARIANT: the hosted OpenAI-LB proxy rejects every /v1 request
            // without a non-empty session-id header. Other providers ignore the
            // header, so one request path serves every upstream.
            match fetch_models(&state, upstream, kind).await {
                Ok(models) => UpstreamCatalogView {
                    name: upstream.name.clone(),
                    models,
                    error: None,
                },
                Err(error) => UpstreamCatalogView {
                    name: upstream.name.clone(),
                    models: Vec::new(),
                    error: Some(error.message),
                },
            }
        }
    }))
    .await;
    Ok(Json(UpstreamModelsView {
        upstreams: catalogs,
    }))
}

#[derive(Debug, Serialize)]
pub(super) struct UpstreamSearchSourcesView {
    pub(super) upstreams: Vec<UpstreamSourceCatalogView>,
}

#[derive(Debug, Serialize)]
pub(super) struct UpstreamSourceCatalogView {
    pub(super) name: String,
    pub(super) sources: Vec<String>,
    pub(super) error: Option<String>,
}

/// The web-search sources each of this account's own upstreams serves. A
/// Thread setting offers exactly these, so an offered choice is always one the
/// call can reach.
pub(super) async fn search_sources(
    State(state): State<AppState>,
    axum::Extension(identity): axum::Extension<Caller>,
) -> Result<Json<UpstreamSearchSourcesView>, ApiError> {
    let upstreams = user_db(&state, &identity.user, true, |connection| {
        load_all(connection)
    })
    .await?;
    // ASSUMPTION: a failing upstream only fails its own group; the browser shows
    // the error next to it and keeps the sources of every healthy upstream.
    let catalogs = futures_util::future::join_all(upstreams.iter().map(|upstream| {
        let state = state.clone();
        async move {
            match fetch_search_sources(&state, upstream).await {
                Ok(sources) => UpstreamSourceCatalogView {
                    name: upstream.name.clone(),
                    sources,
                    error: None,
                },
                Err(error) => UpstreamSourceCatalogView {
                    name: upstream.name.clone(),
                    sources: Vec::new(),
                    error: Some(error.message),
                },
            }
        }
    }))
    .await;
    Ok(Json(UpstreamSearchSourcesView {
        upstreams: catalogs,
    }))
}

/// Reads the sources an upstream reports for this account. An upstream that
/// does not serve the endpoint offers nothing and its error says why.
async fn fetch_search_sources(
    state: &AppState,
    upstream: &Upstream,
) -> Result<Vec<String>, ApiError> {
    #[derive(Deserialize)]
    struct Sources {
        #[serde(default)]
        sources: Vec<String>,
    }
    let response = state
        .client
        .get(format!(
            "{}/web-search/sources",
            upstream.base_url.trim_end_matches('/')
        ))
        .bearer_auth(upstream.api_key.as_str())
        .timeout(Duration::from_secs(15))
        .header(SESSION_ID_HEADER, Uuid::new_v4().to_string())
        .send()
        .await?
        .error_for_status()?;
    Ok(response.json::<Sources>().await?.sources)
}

async fn fetch_models(
    state: &AppState,
    upstream: &Upstream,
    kind: Option<&str>,
) -> Result<Vec<String>, ApiError> {
    let mut request = state
        .client
        .get(format!(
            "{}/models",
            upstream.base_url.trim_end_matches('/')
        ))
        .bearer_auth(upstream.api_key.as_str())
        .timeout(Duration::from_secs(15))
        .header(SESSION_ID_HEADER, Uuid::new_v4().to_string());
    if let Some(kind) = kind {
        request = request.query(&[("kind", kind)]);
    }
    let response = request.send().await?.error_for_status()?;
    let catalog = response.json::<ModelCatalog>().await?;
    Ok(catalog.data.into_iter().map(|model| model.id).collect())
}

#[cfg(test)]
#[path = "upstreams/tests.rs"]
mod tests;
