//! Child Threads: the slice a parent grants, the ceilings that bound a branch,
//! and the tree both the model and the console read.

use super::tests::{insert_upstream, test_state};
use super::*;

fn connection() -> Connection {
    let mut connection = Connection::open_in_memory().unwrap();
    ensure_user_schema(&mut connection).unwrap();
    connection
}

fn thread(connection: &Connection, id: &str, parent: Option<&str>, budget: Option<i64>) {
    connection
        .execute(
            "INSERT INTO threads(id,title,model,status,parent_thread_id,budget_usd_nanos,created_at,updated_at)
             VALUES(?,?,?,'idle',?,?,?,?)",
            params![id, id, "model", parent, budget, now(), now()],
        )
        .unwrap();
}

fn spend(connection: &Connection, id: &str, nanos: i64) {
    connection
        .execute(
            "INSERT INTO reasoning_audits(thread_id,model,status,started_at,finished_at,cost_usd_nanos)
             VALUES(?,?,'completed',?,?,?)",
            params![id, "model", now(), now(), nanos],
        )
        .unwrap();
}

fn view(connection: &Connection, id: &str) -> ThreadView {
    load_thread(connection, id).unwrap()
}

#[test]
fn a_child_is_stopped_by_the_slice_its_parent_granted() {
    let connection = connection();
    thread(&connection, "root", None, Some(10_000_000_000));
    thread(&connection, "child", Some("root"), Some(2_000_000_000));
    spend(&connection, "child", 2_500_000_000);
    let exceeded = subthreads::exhausted(&connection, "child")
        .unwrap()
        .unwrap();
    assert!(exceeded.own);
    assert_eq!(exceeded.budget_usd_nanos, 2_000_000_000);
    assert_eq!(exceeded.spent_usd_nanos, 2_500_000_000);
}

#[test]
fn a_child_that_outspent_the_root_with_its_siblings_is_stopped_by_the_root() {
    let connection = connection();
    thread(&connection, "root", None, Some(3_000_000_000));
    thread(&connection, "child", Some("root"), None);
    spend(&connection, "root", 1_000_000_000);
    spend(&connection, "child", 2_500_000_000);
    let exceeded = subthreads::exhausted(&connection, "child")
        .unwrap()
        .unwrap();
    assert!(
        !exceeded.own,
        "the ceiling that ran out belongs to the root"
    );
    assert_eq!(exceeded.spent_usd_nanos, 3_500_000_000);
}

#[test]
fn a_child_with_zero_budget_is_bounded_only_by_its_root() {
    let connection = connection();
    thread(&connection, "root", None, Some(10_000_000_000));
    thread(&connection, "child", Some("root"), Some(0));
    spend(&connection, "child", 9_000_000_000);
    assert!(
        subthreads::exhausted(&connection, "child")
            .unwrap()
            .is_none()
    );
    // The root still bounds the branch, which is what the child's spend hits.
    spend(&connection, "child", 2_000_000_000);
    let root_ceiling = subthreads::exhausted(&connection, "child")
        .unwrap()
        .unwrap();
    assert_eq!(root_ceiling.budget_usd_nanos, 10_000_000_000);
}

#[test]
fn a_slice_must_fit_what_the_parent_has_left() {
    let connection = connection();
    thread(&connection, "root", None, Some(2_000_000_000));
    let root = view(&connection, "root");
    // Nothing spent or promised yet: the whole 2.00 is offerable.
    subthreads::check_child(&connection, &root, Some(2_000_000_000)).unwrap();
    assert!(subthreads::check_child(&connection, &root, Some(2_500_000_000)).is_err());

    spend(&connection, "root", 500_000_000);
    assert!(subthreads::check_child(&connection, &root, Some(1_600_000_000)).is_err());
    subthreads::check_child(&connection, &root, Some(1_500_000_000)).unwrap();
}

#[test]
fn two_children_cannot_be_promised_the_same_money() {
    let connection = connection();
    thread(&connection, "root", None, Some(2_000_000_000));
    thread(&connection, "first", Some("root"), Some(1_500_000_000));
    let root = view(&connection, "root");
    // 1.50 is already promised, so only 0.50 can be offered to a second child.
    assert!(subthreads::check_child(&connection, &root, Some(1_000_000_000)).is_err());
    subthreads::check_child(&connection, &root, Some(500_000_000)).unwrap();
    // A child with no ceiling of its own promises nothing, so it always fits.
    subthreads::check_child(&connection, &root, None).unwrap();
}

#[test]
fn a_branch_may_not_grow_past_three_levels() {
    let connection = connection();
    thread(&connection, "root", None, None);
    thread(&connection, "one", Some("root"), None);
    thread(&connection, "two", Some("one"), None);
    let deep = view(&connection, "two");
    let error = subthreads::check_child(&connection, &deep, None).unwrap_err();
    assert_eq!(error.status, StatusCode::CONFLICT);
    // The level above the deepest one still may.
    let middle = view(&connection, "one");
    subthreads::check_child(&connection, &middle, None).unwrap();
}

#[test]
fn the_tree_reports_flat_nodes_with_depth_and_branch_spend() {
    let connection = connection();
    thread(&connection, "root", None, Some(5_000_000_000));
    thread(&connection, "first", Some("root"), Some(2_000_000_000));
    thread(&connection, "second", Some("root"), None);
    thread(&connection, "leaf", Some("first"), Some(1_000_000_000));
    spend(&connection, "root", 100_000_000);
    spend(&connection, "first", 200_000_000);
    spend(&connection, "leaf", 300_000_000);
    let tree = subthreads::tree(&connection, "root", 2).unwrap();
    assert_eq!(tree.pool.budget_usd, Some(5.0));
    assert_eq!(tree.pool.subtree_spent_usd, 0.6);
    // A grandchild's slice is drawn from its own parent's, so only the direct
    // children's promises occupy the root's pool.
    assert_eq!(tree.pool.allotted_usd, 2.0);
    assert_eq!(tree.pool.remaining_usd, Some(2.4));
    let ids = tree
        .nodes
        .iter()
        .map(|node| (node.thread_id.as_str(), node.depth))
        .collect::<Vec<_>>();
    assert_eq!(ids, [("first", 1), ("second", 1), ("leaf", 2)]);
    // A branch's spend is the Thread's own plus everything under it.
    let first = tree
        .nodes
        .iter()
        .find(|node| node.thread_id == "first")
        .unwrap();
    assert_eq!(first.subtree_spent_usd, 0.5);
    assert_eq!(first.children, 1);
    // Depth 1 stops at the direct children.
    let shallow = subthreads::tree(&connection, "root", 1).unwrap();
    assert_eq!(shallow.nodes.len(), 2);
}

#[test]
fn a_thread_steers_only_the_threads_below_it() {
    let connection = connection();
    thread(&connection, "root", None, None);
    thread(&connection, "child", Some("root"), None);
    thread(&connection, "grandchild", Some("child"), None);
    thread(&connection, "stranger", None, None);
    assert!(super::subthreads::is_below(&connection, "root", "grandchild").unwrap());
    assert!(!super::subthreads::is_below(&connection, "child", "root").unwrap());
    assert!(!super::subthreads::is_below(&connection, "root", "stranger").unwrap());
    assert!(super::subthreads::require_below(&connection, "child", "root").is_err());
}

#[tokio::test]
async fn a_subcontracted_thread_records_its_parent_and_the_slice_it_was_given() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "subcontract-owner").unwrap();
    insert_upstream(&state, &user, "fixture", "http://127.0.0.1:1").await;
    let parent = create_thread_for(
        &state,
        &user,
        serde_json::from_value(json!({
            "budget_usd_nanos": 2_000_000_000i64,
        }))
        .unwrap(),
        ThreadOrigin::Web,
    )
    .await
    .unwrap();
    let child = create_thread_for(
        &state,
        &user,
        serde_json::from_value(json!({
            "title": "Subcontract",
            "budget_usd_nanos": 500_000_000i64,
        }))
        .unwrap(),
        ThreadOrigin::Child {
            parent_thread_id: parent.id.clone(),
        },
    )
    .await
    .unwrap();
    assert_eq!(child.parent_thread_id.as_deref(), Some(parent.id.as_str()));
    assert_eq!(child.budget_usd_nanos, 500_000_000);
    // The child is a root's opposite: it carries a parent, and a person's own
    // Thread never does.
    assert_eq!(parent.parent_thread_id, None);
    // More than the parent was given is refused rather than silently capped.
    let error = create_thread_for(
        &state,
        &user,
        serde_json::from_value(json!({ "budget_usd_nanos": 9_000_000_000i64 })).unwrap(),
        ThreadOrigin::Child {
            parent_thread_id: parent.id.clone(),
        },
    )
    .await
    .unwrap_err();
    assert_eq!(error.status, StatusCode::CONFLICT);
}

#[tokio::test]
async fn the_tools_grant_read_and_steer_within_the_branch() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "subthread-tools").unwrap();
    insert_upstream(&state, &user, "fixture", "http://127.0.0.1:1").await;
    let parent = create_thread_for(
        &state,
        &user,
        serde_json::from_value(json!({
            "budget_usd_nanos": 2_000_000_000i64,
        }))
        .unwrap(),
        ThreadOrigin::Web,
    )
    .await
    .unwrap();
    let created = subthreads::create_tool_output(
        &state,
        &user,
        &parent.id,
        &json!({"task": "read three filings", "budget_usd": 0.5}).to_string(),
    )
    .await
    .unwrap();
    let child_id = created["thread_id"].as_str().unwrap().to_owned();
    assert_eq!(created["budget_usd"], json!(0.5));
    assert_eq!(created["parent"]["remaining_usd"], json!(1.5));

    let tree = subthreads::list_tool_output(&state, &user, &parent.id, "{}")
        .await
        .unwrap();
    assert_eq!(tree["nodes"].as_array().unwrap().len(), 1);
    assert_eq!(tree["nodes"][0]["depth"], json!(1));
    assert_eq!(tree["nodes"][0]["budget_usd"], json!(0.5));

    // A child may not steer the Thread above it, and a slice may not outgrow
    // the pool it is drawn from.
    assert!(
        subthreads::control_tool_output(
            &state,
            &user,
            &child_id,
            &json!({"thread_id": parent.id, "action": "stop"}).to_string(),
        )
        .await
        .is_err()
    );
    assert!(
        subthreads::control_tool_output(
            &state,
            &user,
            &parent.id,
            &json!({"thread_id": child_id, "action": "top_up", "budget_usd": 9.0}).to_string(),
        )
        .await
        .is_err()
    );
    let raised = subthreads::control_tool_output(
        &state,
        &user,
        &parent.id,
        &json!({"thread_id": child_id, "action": "top_up", "budget_usd": 1.0}).to_string(),
    )
    .await
    .unwrap();
    assert_eq!(raised["budget_usd"], json!(1.0));
    assert_eq!(raised["parent"]["remaining_usd"], json!(1.0));
}

/// The Thread list is the top level, not the whole forest: a Thread a model
/// subcontracted stays in the branch that granted it, so one task never reads
/// as two conversations in the list.
#[tokio::test]
async fn the_thread_list_shows_only_root_threads() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "thread-list-roots").unwrap();
    insert_upstream(&state, &user, "fixture", "http://127.0.0.1:1").await;
    let parent = create_thread_for(
        &state,
        &user,
        serde_json::from_value(json!({
            "title": "Parent",
            "budget_usd_nanos": 1_000_000_000i64,
        }))
        .unwrap(),
        ThreadOrigin::Web,
    )
    .await
    .unwrap();
    let child = create_thread_for(
        &state,
        &user,
        serde_json::from_value(json!({
            "title": "Subcontract",
            "budget_usd_nanos": 200_000_000i64,
        }))
        .unwrap(),
        ThreadOrigin::Child {
            parent_thread_id: parent.id.clone(),
        },
    )
    .await
    .unwrap();

    let page = list_threads_for(
        &state,
        &user,
        ThreadListFilter::active(),
        DEFAULT_THREAD_LIST_LIMIT,
        None,
    )
    .await
    .unwrap();
    assert_eq!(
        page.items.len(),
        1,
        "only the Thread a person started is listed"
    );
    assert_eq!(page.items[0].id, parent.id);
    assert_eq!(
        page.total, 1,
        "the count follows the same filter as the page"
    );
    // Hidden from the list is not gone: the parent still reports the branch,
    // and the child still opens from its own URL.
    assert_eq!(page.items[0].branches, 1);
    assert_eq!(
        read_thread_for(&state, &user, child.id.clone())
            .await
            .unwrap()
            .id,
        child.id
    );

    // Every view of the list is about the top level, search included: a
    // subcontract does not become a conversation because someone typed its
    // title into the search box.
    let searched = ThreadListFilter {
        q: Some("Subcontract".to_owned()),
        ..ThreadListFilter::active()
    };
    let page = list_threads_for(&state, &user, searched, DEFAULT_THREAD_LIST_LIMIT, None)
        .await
        .unwrap();
    assert!(page.items.is_empty());
    assert_eq!(page.total, 0);
}

/// A model is a choice; the endpoint is the account's. Naming a model alone
/// changes only the model, because there is no other half to name.
#[tokio::test]
async fn a_child_naming_only_a_model_changes_only_the_model() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "child-model-only").unwrap();
    insert_upstream(&state, &user, "fixture", "http://127.0.0.1:1").await;
    let parent = create_thread_for(
        &state,
        &user,
        serde_json::from_value(json!({
            "budget_usd_nanos": 1_000_000_000i64,
        }))
        .unwrap(),
        ThreadOrigin::Web,
    )
    .await
    .unwrap();
    let created = subthreads::create_tool_output(
        &state,
        &user,
        &parent.id,
        &json!({"task": "research", "settings": {"model": "gpt-6-astra"}}).to_string(),
    )
    .await
    .unwrap();
    let child = read_thread_for(
        &state,
        &user,
        created["thread_id"].as_str().unwrap().to_owned(),
    )
    .await
    .unwrap();
    assert_eq!(child.model, "gpt-6-astra");

    // Naming nothing inherits the model the parent runs on.
    let bare = subthreads::create_tool_output(
        &state,
        &user,
        &parent.id,
        &json!({"task": "follow up"}).to_string(),
    )
    .await
    .unwrap();
    let bare = read_thread_for(
        &state,
        &user,
        bare["thread_id"].as_str().unwrap().to_owned(),
    )
    .await
    .unwrap();
    assert_eq!(bare.model, parent.model);
}

/// A Thread a person starts is not a subcontract: with no endpoint stored there
/// is nothing to run on, and the caller is told to connect Norm.
#[tokio::test]
async fn a_root_thread_without_an_endpoint_is_refused() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "root-stale-upstream").unwrap();
    let error = create_thread_for(
        &state,
        &user,
        serde_json::from_value(json!({})).unwrap(),
        ThreadOrigin::Web,
    )
    .await
    .unwrap_err();
    assert_eq!(error.status, StatusCode::CONFLICT);
}

fn wrote(connection: &Connection, thread_id: &str, kind: &str, payload: Value) {
    connection
        .execute(
            "INSERT INTO history_records(thread_id,kind,payload,created_at) VALUES(?,?,?,?)",
            params![thread_id, kind, payload.to_string(), now()],
        )
        .unwrap();
}

/// A snapshot is what one request returned; history is what the Thread said. A
/// turn that ends on a tool call leaves the snapshot without text, and the
/// parent must still get the conclusion the Thread already wrote.
#[test]
fn an_answer_falls_back_to_the_last_message_of_the_turn() {
    let connection = connection();
    thread(&connection, "child", None, None);
    wrote(
        &connection,
        "child",
        "input",
        json!({"content": "读这三份财报"}),
    );
    wrote(
        &connection,
        "child",
        "response_output",
        json!({"type":"message","content":[{"type":"output_text","text":"结论：三份财报都读完了。"}]}),
    );
    wrote(
        &connection,
        "child",
        "response_output",
        json!({"type":"function_call","name":"bash","arguments":"{}"}),
    );
    let (text, clipped) = subthreads::answer(&connection, "child").unwrap();
    assert_eq!(text, "结论：三份财报都读完了。");
    assert!(!clipped);
}

/// A message the runtime handed back is narration inside the turn, not a
/// delivery: `notes_continuation` is the runtime's own durable record that the
/// turn was not over and the Thread went on working. A Thread stopped there
/// never delivered anything, so its parent must not be handed that message as
/// the conclusion — that is how `01a1f9a3-1f6a-7f13-bf39-b11029e39139` reported
/// a "round 5" of a task nobody had given it.
#[test]
fn an_answer_never_reports_a_message_the_runtime_handed_back() {
    let connection = connection();
    thread(&connection, "child", None, None);
    wrote(
        &connection,
        "child",
        "input",
        json!({"content": "给线程预设加 use_when"}),
    );
    wrote(
        &connection,
        "child",
        "response_output",
        json!({"type":"message","content":[{"type":"output_text","text":"## 第 5 轮结果：三封邮件已发出"}]}),
    );
    wrote(
        &connection,
        "child",
        "activity",
        json!({"type":"notes_continuation","input_record_id":1,"nudge":1,"open":8}),
    );
    wrote(
        &connection,
        "child",
        "response_output",
        json!({"type":"function_call","name":"bash","arguments":"{}"}),
    );
    wrote(
        &connection,
        "child",
        "tool_output",
        json!({"type":"function_call_output","call_id":"c1"}),
    );
    wrote(
        &connection,
        "child",
        "activity",
        json!({"type":"thread_control","action":"cancel"}),
    );
    let (text, clipped) = subthreads::answer(&connection, "child").unwrap();
    assert!(
        text.is_empty(),
        "a message the runtime handed back was reported as the deliverable: {text}"
    );
    assert!(!clipped);
    // The parent still learns why there is nothing to read.
    let reason = subthreads::empty_answer(&connection, "child", "idle", false).unwrap();
    assert_eq!(reason["kind"], "no-message");
}

/// The exclusion is exactly that record and nothing wider: a turn that ends on a
/// tool call still delivers the message it wrote (see the fallback test above),
/// and the newest message wins when an older one was handed back.
#[test]
fn a_message_written_after_the_hand_back_is_still_the_answer() {
    let connection = connection();
    thread(&connection, "child", None, None);
    wrote(
        &connection,
        "child",
        "input",
        json!({"content": "给线程预设加 use_when"}),
    );
    wrote(
        &connection,
        "child",
        "response_output",
        json!({"type":"message","content":[{"type":"output_text","text":"先做侦察。"}]}),
    );
    wrote(
        &connection,
        "child",
        "activity",
        json!({"type":"notes_continuation","input_record_id":1,"nudge":1,"open":8}),
    );
    wrote(
        &connection,
        "child",
        "response_output",
        json!({"type":"message","content":[{"type":"output_text","text":"PR 已合并，worktree 已删。"}]}),
    );
    let (text, _) = subthreads::answer(&connection, "child").unwrap();
    assert_eq!(text, "PR 已合并，worktree 已删。");
}

/// Some Responses-compatible gateways name a message part `text` instead of
/// `output_text`; a message is a message either way.
#[test]
fn an_answer_accepts_the_older_text_part() {
    let connection = connection();
    thread(&connection, "child", None, None);
    wrote(
        &connection,
        "child",
        "input",
        json!({"content": "读这三份财报"}),
    );
    wrote(
        &connection,
        "child",
        "response_output",
        json!({"type":"message","content":[{"type":"text","text":"结论：都读完了。"}]}),
    );
    let (text, _) = subthreads::answer(&connection, "child").unwrap();
    assert_eq!(text, "结论：都读完了。");
}

/// An empty answer is a fact about the turn: name the stop behind it, because
/// raising a slice, asking a person and retrying are different next steps.
#[test]
fn an_empty_answer_names_the_stop_that_left_it_empty() {
    let connection = connection();
    thread(&connection, "budget", None, None);
    wrote(
        &connection,
        "budget",
        "activity",
        json!({
            "role": "system",
            "content": "Budget exhausted: $0.20 settled of the $0.10 limit.",
            "budget_usd_nanos": 100_000_000i64,
            "spent_usd_nanos": 200_000_000i64,
        }),
    );
    let reason = subthreads::empty_answer(&connection, "budget", "idle", true).unwrap();
    assert_eq!(reason["kind"], "budget");
    assert!(
        reason["detail"]
            .as_str()
            .unwrap()
            .contains("Budget exhausted")
    );

    thread(&connection, "waiting", None, None);
    let reason = subthreads::empty_answer(&connection, "waiting", "idle", true).unwrap();
    assert_eq!(reason["kind"], "blocked");

    thread(&connection, "failed", None, None);
    let reason = subthreads::empty_answer(&connection, "failed", "failed", false).unwrap();
    assert_eq!(reason["kind"], "failed");

    thread(&connection, "quiet", None, None);
    let reason = subthreads::empty_answer(&connection, "quiet", "idle", false).unwrap();
    assert_eq!(reason["kind"], "no-message");
}

/// A branch row reads like the Thread list: the same status it would show, plus
/// the Thread's own tokens, cache rate and settled cost.
#[test]
fn a_branch_row_reports_the_status_and_usage_the_list_would() {
    let connection = connection();
    thread(&connection, "root", None, Some(10_000_000_000));
    thread(&connection, "child", Some("root"), Some(2_000_000_000));
    // The child answered, so it reads as completed rather than as an idle dot.
    connection
        .execute(
            "INSERT INTO history_records(thread_id,kind,payload,created_at) VALUES('child','input','{}',?)",
            [now()],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO history_records(thread_id,kind,payload,created_at) VALUES('child','response_output',?,?)",
            params![json!({"type":"message","content":[]}).to_string(), now()],
        )
        .unwrap();
    connection
        .execute(
            "INSERT INTO reasoning_audits(thread_id,model,status,started_at,finished_at,input_tokens,output_tokens,cached_tokens,cost_usd_nanos)
             VALUES('child','model','completed',?,?,?,?,?,?)",
            params![now(), now(), 1_000i64, 200i64, 400i64, 5_000_000i64],
        )
        .unwrap();
    // A child that never ran has nothing to show, and says so.
    thread(&connection, "quiet", Some("root"), None);
    let tree = subthreads::tree(&connection, "root", 3).unwrap();
    let child = tree
        .nodes
        .iter()
        .find(|node| node.thread_id == "child")
        .unwrap();
    assert_eq!(child.display_status, "completed");
    assert_eq!(child.usage.total_tokens, 1_200);
    assert_eq!(child.usage.cache_hit_rate, Some(0.4));
    assert_eq!(child.usage.cost_usd_nanos, 5_000_000);
    let quiet = tree
        .nodes
        .iter()
        .find(|node| node.thread_id == "quiet")
        .unwrap();
    assert_eq!(quiet.display_status, "ready");
}

/// A child read back names the Thread that subcontracted it, so opening it from
/// its own URL still shows the way back.
#[tokio::test]
async fn a_child_reports_the_title_of_the_thread_above_it() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "child-parent-title").unwrap();
    insert_upstream(&state, &user, "fixture", "http://127.0.0.1:1").await;
    let parent = create_thread_for(
        &state,
        &user,
        serde_json::from_value(json!({
            "title": "Parent task",
        }))
        .unwrap(),
        ThreadOrigin::Web,
    )
    .await
    .unwrap();
    let child = create_thread_for(
        &state,
        &user,
        serde_json::from_value(json!({ "title": "Subcontract" })).unwrap(),
        ThreadOrigin::Child {
            parent_thread_id: parent.id.clone(),
        },
    )
    .await
    .unwrap();
    let read = read_thread_for(&state, &user, child.id.clone())
        .await
        .unwrap();
    assert_eq!(read.parent_thread_id.as_deref(), Some(parent.id.as_str()));
    assert_eq!(read.parent_title.as_deref(), Some("Parent task"));
    // A root has no parent to point at.
    let root = read_thread_for(&state, &user, parent.id.clone())
        .await
        .unwrap();
    assert_eq!(root.parent_title, None);
}

/// Active and blocked children surface ahead of settled ones so a tall branch
/// never hides work that is still running or waiting on a person behind old
/// completed rows (or past the 50-node cap).
#[test]
fn running_and_blocked_children_sort_ahead_of_settled_ones() {
    let connection = connection();
    thread(&connection, "root", None, None);
    for (id, status, blocked, updated_at) in [
        ("settled-newest", "idle", 0, 500i64),
        ("failed-blocked", "failed", 1, 450),
        ("blocked-older", "idle", 1, 200),
        ("running-oldest", "running", 0, 100),
        ("running-newer", "running", 0, 300),
    ] {
        connection
            .execute(
                "INSERT INTO threads(id,title,model,status,blocked,parent_thread_id,created_at,updated_at)
                 VALUES(?,?, 'model', ?, ?, 'root', ?, ?)",
                params![id, id, status, blocked, updated_at, updated_at],
            )
            .unwrap();
    }
    let tree = subthreads::tree(&connection, "root", 3).unwrap();
    let ids = tree
        .nodes
        .iter()
        .map(|node| node.thread_id.as_str())
        .collect::<Vec<_>>();
    assert_eq!(
        ids,
        [
            "running-newer",
            "running-oldest",
            "blocked-older",
            "settled-newest",
            "failed-blocked",
        ]
    );
}

#[test]
fn load_thread_rolls_up_subtree_usage_across_descendants() {
    let connection = connection();
    thread(&connection, "root", None, Some(10_000_000_000));
    thread(&connection, "child", Some("root"), Some(4_000_000_000));
    thread(
        &connection,
        "grandchild",
        Some("child"),
        Some(2_000_000_000),
    );
    thread(&connection, "sibling", Some("root"), Some(3_000_000_000));

    // Seed explicit token + cost audits at every level.
    for (tid, in_tok, out_tok, cache_tok, cost) in [
        ("root", 1_000i64, 100i64, 500i64, 100_000_000i64),
        ("child", 2_000, 200, 1_500, 250_000_000),
        ("grandchild", 3_000, 300, 2_000, 400_000_000),
        ("sibling", 4_000, 400, 4_000, 500_000_000),
    ] {
        connection
            .execute(
                "INSERT INTO reasoning_audits(thread_id,model,status,started_at,input_tokens,output_tokens,cached_tokens,cost_usd_nanos)
                 VALUES(?, 'model', 'completed', 100, ?, ?, ?, ?)",
                params![tid, in_tok, out_tok, cache_tok, cost],
            )
            .unwrap();
    }

    let root = load_thread(&connection, "root").unwrap();
    assert_eq!(root.usage.cost_usd_nanos, 100_000_000);
    assert_eq!(root.usage.total_tokens, 1_100);
    assert_eq!(root.subtree_usage.input_tokens, 10_000);
    assert_eq!(root.subtree_usage.output_tokens, 1_000);
    assert_eq!(root.subtree_usage.total_tokens, 11_000);
    assert_eq!(root.subtree_usage.cached_tokens, 8_000);
    assert_eq!(root.subtree_usage.cache_hit_rate, Some(0.8));
    assert_eq!(root.subtree_usage.cost_usd_nanos, 1_250_000_000);
    assert_eq!(root.subtree_usage.cost_settled_requests, 4);

    // Matches subthreads::tree pool.subtree_spent_usd exactly.
    let tree = subthreads::tree(&connection, "root", 3).unwrap();
    assert!((tree.pool.subtree_spent_usd - 1.25).abs() < 1e-9);

    // Intermediate branch sums itself + grandchild only.
    let child = load_thread(&connection, "child").unwrap();
    assert_eq!(child.usage.cost_usd_nanos, 250_000_000);
    assert_eq!(child.subtree_usage.cost_usd_nanos, 650_000_000);
    assert_eq!(child.subtree_usage.total_tokens, 5_500);

    // Leaf thread subtree_usage equals its own usage.
    let leaf = load_thread(&connection, "grandchild").unwrap();
    assert_eq!(leaf.subtree_usage, leaf.usage);
}

#[tokio::test]
async fn list_threads_and_read_thread_expose_subtree_usage_rollup() {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "subtree-usage-rollup").unwrap();
    insert_upstream(&state, &user, "fixture", "http://127.0.0.1:1").await;
    let root = create_thread_for(
        &state,
        &user,
        serde_json::from_value(json!({
            "title": "Master",
            "budget_usd_nanos": 10_000_000_000i64,
        }))
        .unwrap(),
        ThreadOrigin::Web,
    )
    .await
    .unwrap();
    let child = create_thread_for(
        &state,
        &user,
        serde_json::from_value(json!({
            "title": "Worker",
            "budget_usd_nanos": 5_000_000_000i64,
        }))
        .unwrap(),
        ThreadOrigin::Child {
            parent_thread_id: root.id.clone(),
        },
    )
    .await
    .unwrap();

    let root_id = root.id.clone();
    let child_id = child.id.clone();
    user_db(&state, &user, true, move |conn| {
        conn.execute(
            "INSERT INTO reasoning_audits(thread_id,model,status,started_at,input_tokens,output_tokens,cached_tokens,cost_usd_nanos)
             VALUES(?, 'model', 'completed', 100, 500, 50, 250, 200000000)",
            [&root_id],
        )?;
        conn.execute(
            "INSERT INTO reasoning_audits(thread_id,model,status,started_at,input_tokens,output_tokens,cached_tokens,cost_usd_nanos)
             VALUES(?, 'model', 'completed', 101, 1500, 150, 1250, 1800000000)",
            [&child_id],
        )?;
        Ok(())
    })
    .await
    .unwrap();

    let read = read_thread_for(&state, &user, root.id.clone())
        .await
        .unwrap();
    assert_eq!(read.usage.cost_usd_nanos, 200_000_000);
    assert_eq!(read.subtree_usage.cost_usd_nanos, 2_000_000_000);
    assert_eq!(read.subtree_usage.total_tokens, 2_200);

    let page = list_threads_for(&state, &user, ThreadListFilter::default(), 50, None)
        .await
        .unwrap();
    let listed_root = page.items.iter().find(|t| t.id == root.id).unwrap();
    assert_eq!(listed_root.usage.cost_usd_nanos, 200_000_000);
    assert_eq!(listed_root.subtree_usage.cost_usd_nanos, 2_000_000_000);
}

#[tokio::test]
async fn workspace_control_switch_grants_cross_tree_read_steer_and_detached_spawn_without_inheriting()
 {
    let (_root, state) = test_state();
    let user = user_for_subject(&state, "workspace-control-user").unwrap();
    insert_upstream(&state, &user, "norm", "http://127.0.0.1:9/v1").await;

    // Ordinary root thread starts with workspace_control = false
    let ordinary = create_thread_for(
        &state,
        &user,
        serde_json::from_value(json!({ "title": "普通顶层线程" })).unwrap(),
        ThreadOrigin::Web,
    )
    .await
    .unwrap();
    assert!(!ordinary.workspace_control);

    // Explicitly authorized root thread starts with workspace_control = true
    let commander = create_thread_for(
        &state,
        &user,
        serde_json::from_value(json!({
            "title": "全局总控线程",
            "workspace_control": true
        }))
        .unwrap(),
        ThreadOrigin::Web,
    )
    .await
    .unwrap();
    assert!(commander.workspace_control);

    // Seed a history message on `ordinary` so read_thread and continue have real records
    user_db(&state, &user, true, {
        let oid = ordinary.id.clone();
        move |connection| {
            persist_history_record(
                connection,
                HistoryRecordInsert {
                    thread_id: &oid,
                    kind: "input",
                    payload: &json!({ "role": "user", "content": "请检查构建状态" }),
                    created_at: now(),
                },
            )?;
            persist_history_record(
                connection,
                HistoryRecordInsert {
                    thread_id: &oid,
                    kind: "response_output",
                    payload: &json!({
                        "type": "message",
                        "role": "assistant",
                        "content": [{ "type": "output_text", "text": "构建已经全部通过。" }]
                    }),
                    created_at: now(),
                },
            )?;
            Ok(())
        }
    })
    .await
    .unwrap();

    // 1. Ordinary thread is forbidden from workspace tools, detached spawn, and steering non-child
    assert!(
        subthreads::list_workspace_tool_output(&state, &user, &ordinary.id, "{}")
            .await
            .is_err()
    );
    assert!(
        subthreads::read_thread_tool_output(
            &state,
            &user,
            &ordinary.id,
            &json!({ "thread_id": commander.id }).to_string(),
        )
        .await
        .is_err()
    );
    assert!(
        subthreads::create_tool_output(
            &state,
            &user,
            &ordinary.id,
            &json!({ "task": "detached", "detached": true }).to_string(),
        )
        .await
        .is_err()
    );
    assert!(
        subthreads::control_tool_output(
            &state,
            &user,
            &ordinary.id,
            &json!({ "thread_id": commander.id, "action": "stop" }).to_string(),
        )
        .await
        .is_err()
    );

    // 2. Workspace-control thread can list all workspace threads and read any non-child thread
    let listed = subthreads::list_workspace_tool_output(&state, &user, &commander.id, "{}")
        .await
        .unwrap();
    let threads = listed["threads"].as_array().unwrap();
    assert!(threads.iter().any(|t| t["thread_id"] == ordinary.id));
    assert!(
        threads
            .iter()
            .any(|t| t["thread_id"] == commander.id && t["is_self"] == true)
    );

    let read = subthreads::read_thread_tool_output(
        &state,
        &user,
        &commander.id,
        &json!({ "thread_id": ordinary.id, "limit": 5 }).to_string(),
    )
    .await
    .unwrap();
    assert_eq!(read["title"], "普通顶层线程");
    assert_eq!(read["answer"], "构建已经全部通过。");
    assert_eq!(read["recent_messages"].as_array().unwrap().len(), 2);

    // 3. Self-steering remains forbidden even with workspace_control
    assert!(
        subthreads::control_tool_output(
            &state,
            &user,
            &commander.id,
            &json!({ "thread_id": commander.id, "action": "stop" }).to_string(),
        )
        .await
        .is_err()
    );

    // 4. Workspace-control thread can top_up and stop an unrelated root thread
    let topped = subthreads::control_tool_output(
        &state,
        &user,
        &commander.id,
        &json!({ "thread_id": ordinary.id, "action": "top_up", "budget_usd": 5.0 }).to_string(),
    )
    .await
    .unwrap();
    assert_eq!(topped["budget_usd"], json!(5.0));

    let stopped = subthreads::control_tool_output(
        &state,
        &user,
        &commander.id,
        &json!({ "thread_id": ordinary.id, "action": "stop" }).to_string(),
    )
    .await
    .unwrap();
    assert_eq!(stopped["thread_id"], ordinary.id);

    // 5. Detached creation spawns a root thread that NEVER inherits workspace_control
    let detached = subthreads::create_tool_output(
        &state,
        &user,
        &commander.id,
        &json!({ "title": "独立任务", "task": "hello", "detached": true }).to_string(),
    )
    .await
    .unwrap();
    assert_eq!(detached["detached"], json!(true));
    let detached_id = detached["thread_id"].as_str().unwrap().to_owned();
    let detached_view = read_thread_for(&state, &user, detached_id).await.unwrap();
    assert!(detached_view.parent_thread_id.is_none());
    assert!(!detached_view.workspace_control);

    // 6. Regular child created by commander also NEVER inherits workspace_control
    let child = subthreads::create_tool_output(
        &state,
        &user,
        &commander.id,
        &json!({ "title": "子任务", "task": "hello child" }).to_string(),
    )
    .await
    .unwrap();
    let child_id = child["thread_id"].as_str().unwrap().to_owned();
    let child_view = read_thread_for(&state, &user, child_id).await.unwrap();
    assert_eq!(
        child_view.parent_thread_id.as_deref(),
        Some(commander.id.as_str())
    );
    assert!(!child_view.workspace_control);

    // 7. Voice Master Thread enables workspace_control automatically
    let master = voice::reset_master_thread(
        State(state.clone()),
        axum::Extension(Caller {
            user: user.clone(),
            credential: Credential::Session {
                bearer: String::new(),
            },
        }),
        None,
    )
    .await
    .unwrap()
    .0;
    let master_view = read_thread_for(&state, &user, master.master_thread.id)
        .await
        .unwrap();
    assert!(master_view.workspace_control);

    // 8. Tool surface only exposes workspace tools when workspace_control is on
    let normal_tools = responses_tools_with_workspace(false, true, false, false, false, false);
    let wc_tools = responses_tools_with_workspace(false, true, true, false, false, false);
    let normal_names: Vec<&str> = normal_tools
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    let wc_names: Vec<&str> = wc_tools
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert!(!normal_names.contains(&"list_workspace_threads"));
    assert!(!normal_names.contains(&"read_thread"));
    assert!(wc_names.contains(&"list_workspace_threads"));
    assert!(wc_names.contains(&"read_thread"));
}

async fn wait_test_setup(state: &AppState, name: &str) -> (User, ThreadView) {
    let user = User {
        id: name.to_owned(),
        path: state.data_dir.join(format!("{name}.sqlite3")),
    };
    insert_upstream(state, &user, "mock", "http://127.0.0.1:9").await;
    let parent = create_thread_for(
        state,
        &user,
        CreateThreadInput {
            title: Some("parent".to_owned()),
            model: Some("test-model".to_owned()),
            external_ref: None,
            preset: None,
            reasoning_effort: None,
            service_tier_fast: None,
            context_budget_tokens: None,
            minimal_mode: None,
            image_generation_model: None,
            audio_transcription_model: None,
            search_model: None,
            max_loaded_manuals: None,
            initial_manual_ids: None,
            budget_usd_nanos: None,
            workspace_control: None,
        },
        ThreadOrigin::Web,
    )
    .await
    .unwrap();
    (user, parent)
}

async fn create_child_row(state: &AppState, user: &User, parent_id: &str, title: &str) -> String {
    let id = Uuid::now_v7().to_string();
    let id_db = id.clone();
    let parent_db = parent_id.to_owned();
    let title_db = title.to_owned();
    user_db(state, user, false, move |connection| {
        connection.execute(
            "INSERT INTO threads(id,title,model,status,parent_thread_id,budget_usd_nanos,created_at,updated_at)
             VALUES(?,?,?,'idle',?,0,?,?)",
            params![id_db, title_db, "test-model", parent_db, now(), now()],
        )?;
        Ok(())
    })
    .await
    .unwrap();
    id
}

#[tokio::test]
async fn wait_for_thread_clamp_and_argument_validation() {
    let (_root, state) = test_state();
    let (user, parent) = wait_test_setup(&state, "wait-validation").await;
    let child = create_child_row(&state, &user, &parent.id, "child").await;

    assert_eq!(subthreads::clamp_wait_seconds(None), 300);
    assert_eq!(subthreads::clamp_wait_seconds(Some(0)), 1);
    assert_eq!(subthreads::clamp_wait_seconds(Some(1800)), 1800);
    assert_eq!(subthreads::clamp_wait_seconds(Some(9999)), 1800);

    let (_tx, mut rx) = tokio::sync::watch::channel(false);

    // Empty thread_ids is rejected.
    let err = subthreads::wait_tool_output(
        &state,
        &user,
        &parent.id,
        &json!({ "thread_ids": [] }).to_string(),
        &mut rx,
    )
    .await
    .unwrap_err();
    assert_eq!(err.status, StatusCode::BAD_REQUEST);

    // More than 20 thread_ids is rejected.
    let too_many: Vec<String> = (0..21).map(|_| child.clone()).collect();
    let err = subthreads::wait_tool_output(
        &state,
        &user,
        &parent.id,
        &json!({ "thread_ids": too_many }).to_string(),
        &mut rx,
    )
    .await
    .unwrap_err();
    assert_eq!(err.status, StatusCode::BAD_REQUEST);

    // Passing both thread_ids and legacy thread_id is rejected.
    let err = subthreads::wait_tool_output(
        &state,
        &user,
        &parent.id,
        &json!({ "thread_ids": [child], "thread_id": child }).to_string(),
        &mut rx,
    )
    .await
    .unwrap_err();
    assert_eq!(err.status, StatusCode::BAD_REQUEST);

    // Legacy single thread_id normalizes cleanly into the unified output shape.
    let out = subthreads::wait_tool_output(
        &state,
        &user,
        &parent.id,
        &json!({ "thread_id": child, "timeout_seconds": 1800 }).to_string(),
        &mut rx,
    )
    .await
    .unwrap();
    assert_eq!(out["timed_out"], false);
    assert_eq!(out["settled"].as_array().unwrap().len(), 1);
    assert_eq!(out["settled"][0]["thread_id"], child);
    assert_eq!(out["running"].as_array().unwrap().len(), 0);
}

#[tokio::test]
async fn wait_for_thread_returns_on_first_settled_or_blocked_target() {
    let (_root, state) = test_state();
    let (user, parent) = wait_test_setup(&state, "wait-any").await;
    let child_a = create_child_row(&state, &user, &parent.id, "child-a").await;
    let child_b = create_child_row(&state, &user, &parent.id, "child-b").await;

    user_db(&state, &user, false, {
        let child_a = child_a.clone();
        let child_b = child_b.clone();
        move |connection| {
            connection.execute(
                "UPDATE threads SET status='running' WHERE id=?",
                [&child_a],
            )?;
            persist_history_record(
                connection,
                HistoryRecordInsert {
                    thread_id: &child_a,
                    kind: "response_output",
                    payload: &json!({
                        "type": "function_call",
                        "id": "fc-a",
                        "call_id": "call-a",
                        "name": "bash",
                        "arguments": json!({"worker_id":"w1","summary":"running cargo test","command":"cargo test"}).to_string()
                    }),
                    created_at: now(),
                },
            )?;
            persist_history_record(
                connection,
                HistoryRecordInsert {
                    thread_id: &child_b,
                    kind: "response_output",
                    payload: &json!({
                        "type": "message",
                        "id": "msg-b",
                        "role": "assistant",
                        "status": "completed",
                        "content": [{"type": "output_text", "text": "B finished"}]
                    }),
                    created_at: now(),
                },
            )?;
            Ok(())
        }
    })
    .await
    .unwrap();

    let (_tx, mut rx) = tokio::sync::watch::channel(false);
    let out = subthreads::wait_tool_output(
        &state,
        &user,
        &parent.id,
        &json!({ "thread_ids": [child_a, child_b], "timeout_seconds": 60 }).to_string(),
        &mut rx,
    )
    .await
    .unwrap();

    assert_eq!(out["timed_out"], false);
    let settled = out["settled"].as_array().unwrap();
    let running = out["running"].as_array().unwrap();
    assert_eq!(settled.len(), 1);
    assert_eq!(settled[0]["thread_id"], child_b);
    assert_eq!(settled[0]["status"], "idle");
    assert_eq!(settled[0]["blocked"], false);
    assert_eq!(settled[0]["answer"], "B finished");

    assert_eq!(running.len(), 1);
    assert_eq!(running[0]["thread_id"], child_a);
    assert_eq!(running[0]["status"], "running");
    assert_eq!(running[0]["running_summary"], "running cargo test");

    // Blocking child_a while still `running` wakes wait_for_thread immediately.
    blocked::tool_output(&state, &user, &child_a, "{}")
        .await
        .unwrap();
    let out = subthreads::wait_tool_output(
        &state,
        &user,
        &parent.id,
        &json!({ "thread_ids": [child_a], "timeout_seconds": 60 }).to_string(),
        &mut rx,
    )
    .await
    .unwrap();
    assert_eq!(out["timed_out"], false);
    assert_eq!(out["settled"].as_array().unwrap().len(), 1);
    assert_eq!(out["settled"][0]["thread_id"], child_a);
    assert_eq!(out["settled"][0]["blocked"], true);
}

#[tokio::test]
async fn wait_for_thread_wakes_via_in_process_event_and_interrupts_on_cancel() {
    let (_root, state) = test_state();
    let (user, parent) = wait_test_setup(&state, "wait-events").await;
    let child = create_child_row(&state, &user, &parent.id, "child").await;

    user_db(&state, &user, false, {
        let child = child.clone();
        move |connection| {
            connection.execute("UPDATE threads SET status='running' WHERE id=?", [&child])?;
            Ok(())
        }
    })
    .await
    .unwrap();

    // 1. In-process event wakes well below the 5s fallback tick.
    let wake_state = state.clone();
    let wake_user = user.clone();
    let wake_child = child.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(80)).await;
        user_db(&wake_state, &wake_user, false, {
            let wake_child = wake_child.clone();
            move |connection| {
                connection.execute("UPDATE threads SET status='idle' WHERE id=?", [&wake_child])?;
                Ok(())
            }
        })
        .await
        .unwrap();
        wake_state.notify_thread_settled(&wake_user, &wake_child);
    });

    let (_tx, mut rx) = tokio::sync::watch::channel(false);
    let started = std::time::Instant::now();
    let out = subthreads::wait_tool_output(
        &state,
        &user,
        &parent.id,
        &json!({ "thread_ids": [child], "timeout_seconds": 30 }).to_string(),
        &mut rx,
    )
    .await
    .unwrap();
    let elapsed = started.elapsed();
    assert_eq!(out["timed_out"], false);
    assert!(
        elapsed < Duration::from_millis(1500),
        "expected event wakeup well below 5s fallback tick, took {elapsed:?}"
    );

    // 2. Cancellation interrupts waiting immediately.
    user_db(&state, &user, false, {
        let child = child.clone();
        move |connection| {
            connection.execute("UPDATE threads SET status='running' WHERE id=?", [&child])?;
            Ok(())
        }
    })
    .await
    .unwrap();

    let (cancel_tx, mut cancel_rx) = tokio::sync::watch::channel(false);
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(80)).await;
        let _ = cancel_tx.send(true);
    });
    let started = std::time::Instant::now();
    let err = subthreads::wait_tool_output(
        &state,
        &user,
        &parent.id,
        &json!({ "thread_ids": [child], "timeout_seconds": 30 }).to_string(),
        &mut cancel_rx,
    )
    .await
    .unwrap_err();
    let elapsed = started.elapsed();
    assert!(err.is_cancelled(), "expected cancelled error, got {err:?}");
    assert!(
        elapsed < Duration::from_millis(1000),
        "expected immediate cancel, took {elapsed:?}"
    );
}

#[tokio::test]
async fn multiple_wait_for_thread_calls_run_concurrently_after_sse_completes() {
    let (_root, state) = test_state();
    let (user, parent) = wait_test_setup(&state, "wait-concurrent-sse").await;
    let child_a = create_child_row(&state, &user, &parent.id, "child-a").await;
    let child_b = create_child_row(&state, &user, &parent.id, "child-b").await;

    user_db(&state, &user, false, {
        let parent_id = parent.id.clone();
        let child_a = child_a.clone();
        let child_b = child_b.clone();
        move |connection| {
            connection.execute(
                "UPDATE threads SET status='running' WHERE id IN (?1, ?2, ?3)",
                params![parent_id, child_a, child_b],
            )?;
            Ok(())
        }
    })
    .await
    .unwrap();

    let source_record_idx = user_db(&state, &user, false, {
        let parent_id = parent.id.clone();
        move |connection| {
            persist_history_record(
                connection,
                HistoryRecordInsert {
                    thread_id: &parent_id,
                    kind: "input",
                    payload: &json!({"role":"user","content":"wait for both"}),
                    created_at: now(),
                },
            )
        }
    })
    .await
    .unwrap();

    // Mock SSE server: turn 1 emits two wait_for_thread calls and completes immediately;
    // turn 2 returns a final assistant message.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let address = listener.local_addr().unwrap();
    let (sse_done_tx, sse_done_rx) = tokio::sync::oneshot::channel::<()>();
    let child_a_srv = child_a.clone();
    let child_b_srv = child_b.clone();
    tokio::spawn(async move {
        let mut sse_done_tx = Some(sse_done_tx);
        for turn in 0..2 {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut buf = [0u8; 8192];
            let _ = tokio::io::AsyncReadExt::read(&mut socket, &mut buf).await;
            let body = if turn == 0 {
                let item_a = json!({
                    "type": "function_call",
                    "id": "fc-wait-a",
                    "call_id": "call-wait-a",
                    "name": "wait_for_thread",
                    "arguments": json!({"thread_ids": [child_a_srv], "timeout_seconds": 10}).to_string()
                });
                let item_b = json!({
                    "type": "function_call",
                    "id": "fc-wait-b",
                    "call_id": "call-wait-b",
                    "name": "wait_for_thread",
                    "arguments": json!({"thread_ids": [child_b_srv], "timeout_seconds": 10}).to_string()
                });
                let completed = json!({
                    "id": "resp-1",
                    "status": "completed",
                    "output": [item_a, item_b],
                    "usage": {"input_tokens": 10, "output_tokens": 5}
                });
                format!(
                    "event: response.output_item.done\ndata: {}\n\n\
                     event: response.output_item.done\ndata: {}\n\n\
                     event: response.completed\ndata: {}\n\n",
                    json!({"type": "response.output_item.done", "output_index": 0, "item": item_a}),
                    json!({"type": "response.output_item.done", "output_index": 1, "item": item_b}),
                    json!({"type": "response.completed", "response": completed}),
                )
            } else {
                let msg = json!({
                    "type": "message",
                    "id": "msg-final",
                    "role": "assistant",
                    "status": "completed",
                    "content": [{"type": "output_text", "text": "both settled"}]
                });
                let completed = json!({
                    "id": "resp-2",
                    "status": "completed",
                    "output": [msg],
                    "usage": {"input_tokens": 20, "output_tokens": 5}
                });
                format!(
                    "event: response.output_item.done\ndata: {}\n\n\
                     event: response.completed\ndata: {}\n\n",
                    json!({"type": "response.output_item.done", "output_index": 0, "item": msg}),
                    json!({"type": "response.completed", "response": completed}),
                )
            };
            let response = format!(
                "HTTP/1.1 200 OK\r\ncontent-type: text/event-stream\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            tokio::io::AsyncWriteExt::write_all(&mut socket, response.as_bytes())
                .await
                .unwrap();
            if turn == 0
                && let Some(tx) = sse_done_tx.take()
            {
                let _ = tx.send(());
            }
        }
    });

    // After SSE 1 finishes, verify reasoning_audits already settled before we wake
    // child_a and child_b 1200ms later (ensuring wait time is NOT counted in audit duration).
    let state_waker = state.clone();
    let user_waker = user.clone();
    let parent_id_waker = parent.id.clone();
    let child_a_waker = child_a.clone();
    let child_b_waker = child_b.clone();
    let audit_checked = tokio::spawn(async move {
        sse_done_rx.await.unwrap();
        // Give consume_response_events a brief moment to commit save_response_state.
        tokio::time::sleep(Duration::from_millis(120)).await;
        let (status, duration): (String, i64) = user_db(&state_waker, &user_waker, false, {
            let parent_id_waker = parent_id_waker.clone();
            move |connection| {
                Ok(connection.query_row(
                    "SELECT status, COALESCE(finished_at - started_at, -1) FROM reasoning_audits
                     WHERE thread_id=? ORDER BY id ASC LIMIT 1",
                    [&parent_id_waker],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )?)
            }
        })
        .await
        .unwrap();
        assert_eq!(status, "completed");
        assert!(
            duration <= 1,
            "reasoning_audits should finish before wait_for_thread runs; got {duration}s"
        );

        // Sleep 1100ms, then settle both children simultaneously.
        tokio::time::sleep(Duration::from_millis(1100)).await;
        user_db(&state_waker, &user_waker, false, {
            let child_a_waker = child_a_waker.clone();
            let child_b_waker = child_b_waker.clone();
            move |connection| {
                connection.execute(
                    "UPDATE threads SET status='idle' WHERE id IN (?1, ?2)",
                    params![child_a_waker, child_b_waker],
                )?;
                Ok(())
            }
        })
        .await
        .unwrap();
        state_waker.notify_thread_settled(&user_waker, &child_a_waker);
        state_waker.notify_thread_settled(&user_waker, &child_b_waker);
    });

    let upstream = Upstream {
        name: "mock".to_owned(),
        base_url: format!("http://{address}"),
        api_key: "sk-test".to_owned(),
    };
    let (_tx, mut cancel_rx) = tokio::sync::watch::channel(false);
    let started = std::time::Instant::now();
    let (_, answer) = request_agent(
        &state,
        &user,
        &parent,
        &upstream,
        source_record_idx,
        &mut cancel_rx,
    )
    .await
    .unwrap();
    let total_elapsed = started.elapsed();
    audit_checked.await.unwrap();

    assert_eq!(answer, "both settled");
    // Both waits ran concurrently (~1.2s total, well below 2x sequential wait or 5s fallback).
    assert!(
        total_elapsed < Duration::from_millis(3000),
        "expected concurrent deferred waits, took {total_elapsed:?}"
    );

    // Re-verify the first reasoning_audit duration still excludes the 1.2s wait.
    let first_audit_duration: i64 = user_db(&state, &user, false, {
        let parent_id = parent.id.clone();
        move |connection| {
            Ok(connection.query_row(
                "SELECT finished_at - started_at FROM reasoning_audits
                 WHERE thread_id=? ORDER BY id ASC LIMIT 1",
                [&parent_id],
                |row| row.get(0),
            )?)
        }
    })
    .await
    .unwrap();
    assert!(
        first_audit_duration <= 1,
        "first reasoning_audit duration must not include wait_for_thread time, got {first_audit_duration}s"
    );
}
