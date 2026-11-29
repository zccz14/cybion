use super::tests::{insert_upstream, test_state};
use super::*;

struct Fixture {
    _root: tempfile::TempDir,
    state: AppState,
    user: User,
}

async fn fixture() -> Fixture {
    let (root, state) = test_state();
    let user = user_for_subject(&state, "norm-owner").unwrap();
    // Create the database the way a settings page load does, so `read` has a
    // file to open without creating one behind the user's back.
    user_db(&state, &user, true, |connection| {
        upstreams::load_all(connection)
    })
    .await
    .unwrap();
    Fixture {
        _root: root,
        state,
        user,
    }
}

fn identity(f: &Fixture) -> axum::Extension<Caller> {
    axum::Extension(Caller {
        user: f.user.clone(),
        credential: Credential::Session {
            bearer: "owner-auth-fixture".into(),
        },
    })
}

async fn read(f: &Fixture) -> norm::NormView {
    norm::read(State(f.state.clone()), identity(f))
        .await
        .unwrap()
        .0
}

async fn switch(f: &Fixture, api_key: &str) -> Result<norm::NormView, ApiError> {
    norm::update(
        State(f.state.clone()),
        identity(f),
        Json(norm::SwitchInput {
            api_key: api_key.to_owned(),
        }),
    )
    .await
    .map(|Json(view)| view)
}

async fn endpoint_of(f: &Fixture) -> Option<Upstream> {
    user_db(&f.state, &f.user, false, |connection| {
        upstreams::account(connection)
    })
    .await
    .unwrap()
}

async fn insert_thread(f: &Fixture, id: &str, upstream_id: Option<&str>) {
    let id = id.to_owned();
    let upstream_id = upstream_id.map(str::to_owned);
    user_db(&f.state, &f.user, true, move |connection| {
        connection.execute(
            "INSERT INTO threads(id,title,model,upstream_id,status,created_at,updated_at) VALUES(?,?,?,?, 'idle',?,?)",
            params![id, "fixture thread", DEFAULT_MODEL, upstream_id, now(), now()],
        )?;
        Ok(())
    })
    .await
    .unwrap()
}

/// The Thread still carries the endpoint id it was created with, and nothing
/// tests it any more: settings are account-wide, so a switch has no per-Thread
/// bookkeeping to do.
async fn thread_upstream(f: &Fixture, id: &str) -> Option<String> {
    let id = id.to_owned();
    user_db(&f.state, &f.user, false, move |connection| {
        Ok(connection
            .query_row("SELECT upstream_id FROM threads WHERE id=?", [&id], |row| {
                row.get::<_, Option<String>>(0)
            })
            .optional()?
            .flatten())
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn reading_before_any_key_says_the_account_has_no_endpoint() {
    let f = fixture().await;
    let view = read(&f).await;
    assert!(!view.configured);
    assert_eq!(view.base_url, "https://norm.ntnl.io/v1");
    assert!(endpoint_of(&f).await.is_none());
}

#[tokio::test]
async fn switching_stores_the_key_as_the_account_endpoint() {
    let f = fixture().await;
    let view = switch(&f, "sk-norm-pasted").await.unwrap();
    assert!(view.configured);
    assert_eq!(view.base_url, "https://norm.ntnl.io/v1");

    let endpoint = endpoint_of(&f).await.expect("the account has an endpoint");
    assert_eq!(endpoint.base_url, "https://norm.ntnl.io/v1");
    assert_eq!(endpoint.api_key, "sk-norm-pasted");
    assert_eq!(endpoint.name, "norm.ntnl.io");

    // Reading it back is the same fact, and there is nothing else to list.
    assert!(read(&f).await.configured);
    let listed = user_db(&f.state, &f.user, false, |connection| {
        upstreams::load_all(connection)
    })
    .await
    .unwrap();
    assert_eq!(listed.len(), 1);
}

#[tokio::test]
async fn switching_again_rewrites_the_same_endpoint() {
    let f = fixture().await;
    switch(&f, "sk-norm-first").await.unwrap();
    switch(&f, "sk-norm-second").await.unwrap();
    let endpoint = endpoint_of(&f).await.expect("the account has an endpoint");
    assert_eq!(endpoint.api_key, "sk-norm-second");
    let all = user_db(&f.state, &f.user, false, |connection| {
        upstreams::load_all(connection)
    })
    .await
    .unwrap();
    assert_eq!(all.len(), 1, "one endpoint per account, rewritten in place");
}

#[tokio::test]
async fn switching_replaces_a_legacy_endpoint_instead_of_adding_one() {
    let f = fixture().await;
    insert_upstream(&f.state, &f.user, "legacy", "https://legacy.example/v1").await;
    insert_thread(&f, "thread-on-legacy", Some("legacy")).await;

    switch(&f, "sk-norm-pasted").await.unwrap();
    let endpoint = endpoint_of(&f).await.expect("the account has an endpoint");
    assert_eq!(endpoint.base_url, "https://norm.ntnl.io/v1");
    assert_eq!(endpoint.api_key, "sk-norm-pasted");

    // The Thread keeps the id it was written with: nothing resolves through it.
    assert_eq!(
        thread_upstream(&f, "thread-on-legacy").await.as_deref(),
        Some("legacy")
    );
}

#[tokio::test]
async fn clearing_the_key_leaves_the_account_without_an_endpoint() {
    let f = fixture().await;
    switch(&f, "sk-norm-pasted").await.unwrap();
    let view = switch(&f, "").await.unwrap();
    assert!(!view.configured);
    assert!(endpoint_of(&f).await.is_none());
    assert!(!read(&f).await.configured);
}

#[tokio::test]
async fn a_key_with_control_characters_is_refused() {
    let f = fixture().await;
    assert!(switch(&f, "sk-bad\nkey").await.is_err());
    assert!(endpoint_of(&f).await.is_none());
}
