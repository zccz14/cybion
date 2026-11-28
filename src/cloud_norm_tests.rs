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
    // `read` opens the database without creating it, the way a settings page load
    // does for a user who has never written anything.
    // `read` opens the database without creating it, the way a settings page load
    // does for a user who has never written anything.
    let seeded = &state;
    let owner = &user;
    user_db(seeded, owner, true, |connection| {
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

async fn upstreams_of(f: &Fixture) -> Vec<Upstream> {
    user_db(&f.state, &f.user, false, |connection| {
        upstreams::load_all(connection)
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

async fn default_upstream(f: &Fixture) -> Option<String> {
    user_db(&f.state, &f.user, false, |connection| {
        Ok(connection
            .query_row(
                "SELECT upstream_id FROM thread_defaults WHERE id=1",
                [],
                |row| row.get::<_, Option<String>>(0),
            )
            .optional()?
            .flatten())
    })
    .await
    .unwrap()
}

async fn set_default_upstream(f: &Fixture, id: &str) {
    let id = id.to_owned();
    user_db(&f.state, &f.user, true, move |connection| {
        connection.execute(
            "INSERT INTO thread_defaults(id,model,upstream_id,reasoning_effort,service_tier_fast,context_budget_tokens,minimal_mode) VALUES(1,?,?,?,0,?,0)
             ON CONFLICT(id) DO UPDATE SET upstream_id=excluded.upstream_id",
            params![DEFAULT_MODEL, id, "medium", DEFAULT_CONTEXT_BUDGET_TOKENS],
        )?;
        Ok(())
    })
    .await
    .unwrap()
}

#[tokio::test]
async fn switching_stores_a_norm_row_on_the_gateway_and_points_threads_at_it() {
    let f = fixture().await;
    let normai = insert_upstream(&f.state, &f.user, "NormAI", "https://normai.ntnl.io/v1").await;
    insert_thread(&f, "thread-on-normai", Some(&normai.id)).await;
    insert_thread(&f, "thread-unbound", None).await;
    set_default_upstream(&f, &normai.id).await;

    let view = switch(&f, "sk-norm-pasted").await.unwrap();
    assert!(view.configured);
    assert_eq!(view.base_url, "https://norm.ntnl.io/v1");

    let upstreams = upstreams_of(&f).await;
    assert_eq!(upstreams.len(), 2, "Norm adds exactly one row");
    let norm_row = upstreams
        .iter()
        .find(|upstream| norm::is_norm(upstream))
        .unwrap();
    assert_eq!(norm_row.name, "Norm");
    assert_eq!(norm_row.base_url, "https://norm.ntnl.io/v1");
    assert_eq!(norm_row.api_key, "sk-norm-pasted");

    // The whole account moves: a Thread on the account default and a Thread with
    // no endpoint at all. This is the switch's point.
    assert_eq!(
        thread_upstream(&f, "thread-on-normai").await.as_deref(),
        Some(norm_row.id.as_str())
    );
    assert_eq!(
        thread_upstream(&f, "thread-unbound").await.as_deref(),
        Some(norm_row.id.as_str())
    );
    assert_eq!(
        default_upstream(&f).await.as_deref(),
        Some(norm_row.id.as_str())
    );
}

#[tokio::test]
async fn switching_leaves_a_hand_picked_upstream_alone() {
    let f = fixture().await;
    let normai = insert_upstream(&f.state, &f.user, "NormAI", "https://normai.ntnl.io/v1").await;
    let other = insert_upstream(
        &f.state,
        &f.user,
        "DeepSeek",
        "https://api.deepseek.example/v1",
    )
    .await;
    insert_thread(&f, "explicit", Some(&other.id)).await;
    set_default_upstream(&f, &other.id).await;

    switch(&f, "sk-norm-pasted").await.unwrap();

    // An explicit endpoint outranks an account-wide switch.
    assert_eq!(
        thread_upstream(&f, "explicit").await.as_deref(),
        Some(other.id.as_str())
    );
    assert_eq!(
        default_upstream(&f).await.as_deref(),
        Some(other.id.as_str())
    );
    assert_eq!(upstreams_of(&f).await.len(), 3);
    let _ = normai;
}

#[tokio::test]
async fn switching_again_rewrites_the_same_row() {
    let f = fixture().await;
    switch(&f, "sk-norm-first").await.unwrap();
    switch(&f, "sk-norm-second").await.unwrap();

    let upstreams = upstreams_of(&f).await;
    assert_eq!(
        upstreams.len(),
        1,
        "a second paste is not a second endpoint"
    );
    assert_eq!(upstreams[0].api_key, "sk-norm-second");
}

#[tokio::test]
async fn clearing_the_key_hands_the_account_back_to_normai() {
    let f = fixture().await;
    let normai = insert_upstream(&f.state, &f.user, "NormAI", "https://normai.ntnl.io/v1").await;
    insert_thread(&f, "thread", Some(&normai.id)).await;
    switch(&f, "sk-norm-pasted").await.unwrap();

    let view = switch(&f, "").await.unwrap();
    assert!(!view.configured);

    // The Norm row is gone and everything it held goes back to NormAI.
    let upstreams = upstreams_of(&f).await;
    assert_eq!(upstreams.len(), 1);
    assert_eq!(upstreams[0].id, normai.id);
    assert_eq!(
        thread_upstream(&f, "thread").await.as_deref(),
        Some(normai.id.as_str())
    );
}

#[tokio::test]
async fn clearing_without_a_normai_row_leaves_threads_unbound_rather_than_dangling() {
    let f = fixture().await;
    insert_thread(&f, "thread", None).await;
    switch(&f, "sk-norm-pasted").await.unwrap();

    switch(&f, "").await.unwrap();

    assert!(upstreams_of(&f).await.is_empty());
    // A NULL endpoint makes the next turn say "configure an upstream"; a row
    // pointing at a deleted upstream would fail in a way nobody can act on.
    assert_eq!(thread_upstream(&f, "thread").await, None);
}

#[tokio::test]
async fn the_managed_normai_connect_refuses_while_the_account_runs_on_norm() {
    let f = fixture().await;
    switch(&f, "sk-norm-pasted").await.unwrap();

    let error = normai::connect_for(&f.state, &f.user, "owner-auth-fixture")
        .await
        .unwrap_err();
    assert!(
        error.message.contains("runs on Norm"),
        "a Norm account must not also mint a NormAI credential: {}",
        error.message
    );
    assert_eq!(
        upstreams_of(&f).await.len(),
        1,
        "and it must not add a second row"
    );
}

#[tokio::test]
async fn reading_reports_the_gateway_the_account_runs_on() {
    let f = fixture().await;
    assert!(!read(&f).await.configured);
    switch(&f, "sk-norm-pasted").await.unwrap();
    let view = read(&f).await;
    assert!(view.configured);
    assert_eq!(view.base_url, "https://norm.ntnl.io/v1");
}
