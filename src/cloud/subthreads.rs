//! Child Threads (子线程) and the pool of money they draw on.
//!
//! A Thread may hand one task to a new child Thread and name the slice of its
//! own USD budget that child may spend. The durable state is one column:
//! `threads.parent_thread_id`. A slice is a number on a row, taking one back is
//! writing a smaller one, and a child that finishes under its slice returns
//! nothing because nothing was ever debited.
//!
//! One rule bounds the whole branch: before a Thread starts another request,
//! every Thread above it that carries a ceiling is compared with what its whole
//! branch has settled. A slice therefore can never outlive the budget that
//! granted it, and the total stays in the root — the Thread a person created,
//! and the only one whose budget falls back to the account default.
//!
//! The gate reads settled cost, so it is a bound one request wide per running
//! Thread: the same honesty the single-Thread budget already had, now shared by
//! a branch instead of one Thread.

use super::*;

use blocked::dollars;

/// Deepest a Thread may sit below a root. Each level is a whole context of its
/// own: it costs a prompt and a person's attention, and three is the deepest
/// branch still readable at a glance. It also keeps both walks — up to the
/// ceilings, down the branch — bounded by a constant.
pub(super) const MAX_DEPTH: i64 = 3;
/// Branches one tree read answers with before it says it truncated.
const MAX_TREE_NODES: usize = 50;
/// Characters of a child's final message a parent may read. That message is the
/// deliverable; anything longer belongs in a file, and the path is short.
const MAX_ANSWER_CHARS: usize = 4000;
const DEFAULT_WAIT_SECONDS: u64 = 300;
const MAX_WAIT_SECONDS: u64 = 1800;
const MAX_WAIT_THREADS: usize = 20;
const WAIT_FALLBACK_TICK: Duration = Duration::from_secs(5);
const DEFAULT_TREE_DEPTH: i64 = 1;
const MAX_TREE_DEPTH: i64 = 3;
/// Maximum consecutive hand-backs a parent receives in one turn while direct
/// children stay blocked without being resolved. Reaching the limit auto-blocks
/// the parent so a parent never completes over an unresolved blocked child.
pub(super) const MAX_BLOCKED_FOLLOW_UPS: i64 = 12;
const TYPE_CHILD_CONTINUE: &str = "children_continuation";
const CHILD_FOLLOW_UP_ANSWER_CHARS: usize = 1200;

/// A settled amount the way every tool here reports it: dollars to the
/// nanodollar, as a number the model can compare without parsing a string.
fn usd(nanos: i64) -> f64 {
    (nanos as f64 / 1_000_000_000.0 * 10_000.0).round() / 10_000.0
}

/// The ceiling one row carries, given where it sits. A root follows the account
/// default when it has no override of its own. Every other Thread reads its own
/// column only: a slice its parent granted must never widen into the
/// account-wide default, because a subcontract whose price nobody named is a
/// bug and inheriting it silently would make the root's total unenforceable.
fn effective_budget(thread: &ThreadView) -> i64 {
    thread.budget_usd_nanos
}

/// Settled spend of one Thread and everything below it.
fn subtree_spent(connection: &Connection, thread_id: &str) -> Result<i64, ApiError> {
    Ok(connection.query_row(
        "WITH RECURSIVE sub(id) AS (
           SELECT id FROM threads WHERE id=?1
           UNION ALL SELECT t.id FROM sub JOIN threads t ON t.parent_thread_id=sub.id
         )
         SELECT COALESCE(SUM(a.cost_usd_nanos),0) FROM reasoning_audits a
          WHERE a.thread_id IN (SELECT id FROM sub)",
        [thread_id],
        |row| row.get(0),
    )?)
}

/// What this Thread has promised to the Threads directly below it. A slice
/// counts from the moment it is granted: an unspent promise is what keeps a
/// second child from being promised the same money.
fn allotted(connection: &Connection, thread_id: &str) -> Result<i64, ApiError> {
    Ok(connection.query_row(
        "SELECT COALESCE(SUM(budget_usd_nanos),0) FROM threads
          WHERE parent_thread_id=? AND budget_usd_nanos>0",
        [thread_id],
        |row| row.get(0),
    )?)
}

/// How deep one Thread sits: 0 for a root.
pub(super) fn depth_of(connection: &Connection, thread_id: &str) -> Result<i64, ApiError> {
    Ok(connection.query_row(
        "WITH RECURSIVE up(id,parent_thread_id,depth) AS (
           SELECT id,parent_thread_id,0 FROM threads WHERE id=?1
           UNION ALL
           SELECT t.id,t.parent_thread_id,up.depth+1 FROM up JOIN threads t ON t.id=up.parent_thread_id
         ) SELECT COALESCE(MAX(depth),0) FROM up",
        [thread_id],
        |row| row.get(0),
    )?)
}

#[derive(Serialize)]
pub(super) struct Pool {
    pub(super) thread_id: String,
    /// The ceiling this Thread carries; `None` when it has none of its own.
    pub(super) budget_usd: Option<f64>,
    /// Settled spend of this Thread and every Thread below it.
    pub(super) subtree_spent_usd: f64,
    /// Promised to the Threads below, spent or not.
    pub(super) allotted_usd: f64,
    /// `budget - spent - allotted`; `None` when the Thread carries no ceiling.
    pub(super) remaining_usd: Option<f64>,
}

fn pool(connection: &Connection, thread_id: &str) -> Result<Pool, ApiError> {
    let thread = load_thread(connection, thread_id)?;
    let ceiling = match effective_budget(&thread) {
        0 => None,
        nanos => Some(nanos),
    };
    let spent = subtree_spent(connection, thread_id)?;
    let promised = allotted(connection, thread_id)?;
    Ok(Pool {
        thread_id: thread_id.to_owned(),
        budget_usd: ceiling.map(usd),
        subtree_spent_usd: usd(spent),
        allotted_usd: usd(promised),
        remaining_usd: ceiling.map(|nanos| usd((nanos - spent - promised).max(0))),
    })
}

/// The ceiling that ran out, and whose it was. A Thread stopped by a slice its
/// parent granted must not read as one whose owner is out of money, and the
/// person reading the record needs to know which Thread to open.
pub(super) struct Exceeded {
    pub title: String,
    pub budget_usd_nanos: i64,
    pub spent_usd_nanos: i64,
    /// True when the ceiling is this Thread's own; false when it belongs to a
    /// Thread above it.
    pub own: bool,
}

/// Walks from one Thread up to its root and answers the first ceiling that no
/// longer covers the branch below it.
///
/// The chain is walked rather than only the Thread itself because a slice is
/// spent under its parent's budget too: a child left running after the root is
/// exhausted would spend money nobody has. One statement, one row per level.
pub(super) fn exhausted(
    connection: &Connection,
    thread_id: &str,
) -> Result<Option<Exceeded>, ApiError> {
    let mut statement = connection.prepare(
        "WITH RECURSIVE up(id,title,parent_thread_id,budget,depth) AS (
           SELECT id,title,parent_thread_id,COALESCE(budget_usd_nanos,0),0
             FROM threads WHERE id=?1
           UNION ALL
           SELECT t.id,t.title,t.parent_thread_id,COALESCE(t.budget_usd_nanos,0),up.depth+1
             FROM up JOIN threads t ON t.id=up.parent_thread_id
         )
         SELECT up.id,up.title,up.depth,up.budget,
                (WITH RECURSIVE down(id) AS (
                   SELECT up.id
                   UNION ALL SELECT t.id FROM down JOIN threads t ON t.parent_thread_id=down.id)
                 SELECT COALESCE(SUM(a.cost_usd_nanos),0) FROM reasoning_audits a
                  WHERE a.thread_id IN (SELECT id FROM down)) AS spent
           FROM up ORDER BY up.depth",
    )?;
    let rows = statement.query_map(params![thread_id], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, i64>(2)?,
            row.get::<_, i64>(3)?,
            row.get::<_, i64>(4)?,
        ))
    })?;
    for row in rows {
        let (_, title, depth, budget, spent) = row?;
        if budget > 0 && spent >= budget {
            return Ok(Some(Exceeded {
                title,
                budget_usd_nanos: budget,
                spent_usd_nanos: spent,
                own: depth == 0,
            }));
        }
    }
    Ok(None)
}

/// Refuses a child the branch cannot afford, or one that would hang too deep.
/// Runs inside the transaction that inserts the child, so two children created
/// at the same moment cannot both be promised money only one of them fits.
pub(super) fn check_child(
    connection: &Connection,
    parent: &ThreadView,
    child_budget_usd_nanos: Option<i64>,
) -> Result<(), ApiError> {
    let depth = depth_of(connection, &parent.id)? + 1;
    if depth >= MAX_DEPTH {
        return Err(ApiError::conflict(format!(
            "a Thread may not create another one {MAX_DEPTH} levels deep"
        )));
    }
    let ceiling = effective_budget(parent);
    let slice = child_budget_usd_nanos.unwrap_or(0);
    if ceiling > 0 && slice > 0 {
        let spent = subtree_spent(connection, &parent.id)?;
        let promised = allotted(connection, &parent.id)?;
        if spent + promised + slice > ceiling {
            return Err(ApiError::conflict(format!(
                "this Thread can offer {} more: {} is settled, {} is already promised, \
                 and its own ceiling is {}",
                dollars(ceiling.saturating_sub(spent + promised)),
                dollars(spent),
                dollars(promised),
                dollars(ceiling),
            )));
        }
    }
    Ok(())
}

/// True when `target` sits below `caller`. A Thread steers only its own branch:
/// one that could steer its parent would let a subcontracted Thread rewrite the
/// plan that sent it.
pub(super) fn is_below(
    connection: &Connection,
    caller: &str,
    target: &str,
) -> Result<bool, ApiError> {
    Ok(connection.query_row(
        "WITH RECURSIVE up(id,parent_thread_id) AS (
           SELECT id,parent_thread_id FROM threads WHERE id=?1
           UNION ALL
           SELECT t.id,t.parent_thread_id FROM up JOIN threads t ON t.id=up.parent_thread_id
         ) SELECT EXISTS(SELECT 1 FROM up WHERE id=?2)",
        params![target, caller],
        |row| row.get(0),
    )?)
}

/// Refuses a target this Thread does not own. Everything a Thread may do to a
/// child passes through here, so the rule is written once.
pub(super) fn require_below(
    connection: &Connection,
    caller: &str,
    target: &str,
) -> Result<(), ApiError> {
    is_below(connection, caller, target)?
        .then_some(())
        .ok_or_else(|| ApiError::not_found("no Thread below this one with that id"))
}

pub(super) fn has_workspace_control(
    connection: &Connection,
    thread_id: &str,
) -> Result<bool, ApiError> {
    Ok(connection
        .query_row(
            "SELECT workspace_control FROM threads WHERE id=?",
            [thread_id],
            |row| row.get::<_, i64>(0),
        )
        .optional()?
        .is_some_and(|flag| flag != 0))
}

fn require_workspace_control(connection: &Connection, caller: &str) -> Result<(), ApiError> {
    if has_workspace_control(connection, caller)? {
        Ok(())
    } else {
        Err(ApiError::forbidden(
            "workspace control is not enabled on this Thread",
        ))
    }
}

/// Authorizes `caller` to inspect/wait/steer `target`:
/// - Self-steering is always forbidden.
/// - With `workspace_control`, any existing non-self Thread in this account is allowed.
/// - Without `workspace_control`, strictly requires `target` to sit below `caller`.
fn require_manageable(
    connection: &Connection,
    caller: &str,
    target: &str,
) -> Result<bool, ApiError> {
    if caller == target {
        return Err(ApiError::bad_request("a Thread cannot steer itself"));
    }
    if has_workspace_control(connection, caller)? {
        let exists: bool = connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM threads WHERE id=?)",
            [target],
            |row| row.get(0),
        )?;
        if !exists {
            return Err(ApiError::not_found("thread not found"));
        }
        return Ok(true);
    }
    require_below(connection, caller, target)?;
    Ok(false)
}

/// id, title, depth, status, blocked, slice, updated_at — one row of the branch
/// listing before it is turned into a `TreeNode`.
type BranchRow = (
    String,
    String,
    i64,
    // display_status, then the stored status.
    String,
    String,
    bool,
    Option<i64>,
    i64,
    // model, reasoning_effort
    String,
    String,
    ThreadUsage,
);

#[derive(Serialize)]
pub(super) struct TreeNode {
    pub(super) thread_id: String,
    pub(super) title: String,
    /// 1 for a direct child, more for a grandchild.
    pub(super) depth: i64,
    pub(super) status: String,
    /// Waiting on the Thread above it, which is the one that has to answer.
    pub(super) blocked: bool,
    pub(super) budget_usd: Option<f64>,
    pub(super) subtree_spent_usd: f64,
    pub(super) children: i64,
    /// What the console row shows: the same status the Thread list computes,
    /// from the same evidence, so a branch reads like a compact Thread list and
    /// a finished child shows a check instead of a grey dot.
    pub(super) display_status: String,
    /// This Thread's own usage — tokens, cache hit rate, settled cost — not its
    /// branch's, so a row never claims the children's spend as its own.
    pub(super) usage: ThreadUsage,
    /// Model and reasoning effort this child runs on: the decision a parent made
    /// when it subcontracted the work, shown on the row so nobody has to open
    /// the Thread to read it.
    pub(super) model: String,
    pub(super) reasoning_effort: String,
    pub(super) updated_at: i64,
}

#[derive(Serialize)]
pub(super) struct TreeView {
    /// The Thread the listing was asked from: what it may still grant.
    pub(super) pool: Pool,
    /// Flat and depth-ordered: a tree shape would cost the reader more than the
    /// depth column already tells it.
    pub(super) nodes: Vec<TreeNode>,
    pub(super) truncated: bool,
}

/// One read model behind both `list_thread_tree` and the branch view in the web
/// console, so the model and the person never read two different numbers.
/// The status a branch row shows, computed exactly the way the Thread list
/// computes it: a Thread that answered is `completed` (a check, not a grey dot),
/// one stopped by its user is `stopped`, and one that never ran is `ready`.
fn node_status(
    status: &str,
    blocked: bool,
    boundary_kind: Option<&str>,
    boundary_action: Option<&str>,
) -> &'static str {
    match (status, blocked, boundary_kind, boundary_action) {
        ("failed", ..) => "failed",
        ("running", _, Some("activity"), Some("compact")) => "compacting",
        ("running", ..) => "running",
        (_, true, ..) => "blocked",
        (_, _, None, _) => "ready",
        (_, _, Some("activity"), Some("cancel")) => "stopped",
        _ => "completed",
    }
}

pub(super) fn tree(
    connection: &Connection,
    root_id: &str,
    depth: i64,
) -> Result<TreeView, ApiError> {
    load_thread(connection, root_id)?;
    let mut statement = connection.prepare(&format!(
        "WITH RECURSIVE down(id,depth) AS (
           SELECT id,0 FROM threads WHERE id=?1
           UNION ALL
           SELECT t.id,down.depth+1 FROM down JOIN threads t ON t.parent_thread_id=down.id
            WHERE down.depth < ?2
         )
         SELECT t.id,t.title,down.depth,t.status,t.blocked,t.budget_usd_nanos,t.updated_at,
                t.model,t.reasoning_effort,
                COALESCE(u.input_tokens,0),COALESCE(u.output_tokens,0),
                COALESCE(u.cached_tokens,0),COALESCE(u.missing_cache_requests,0),
                COALESCE(u.cost_usd_nanos,0),COALESCE(u.cost_settled_requests,0),
                boundary.kind,json_extract(boundary.payload,'$.action')
           FROM down JOIN threads t ON t.id=down.id
           LEFT JOIN ({THREAD_USAGE_SELECT} WHERE thread_id IN (SELECT id FROM down)
                      GROUP BY thread_id) u ON u.thread_id=t.id
           LEFT JOIN history_records boundary ON boundary.id=(
             SELECT MAX(id) FROM (
               SELECT MAX(id) AS id FROM history_records INDEXED BY history_records_thread_kind_created
                 WHERE thread_id=t.id AND kind='input'
               UNION ALL
               SELECT MAX(id) FROM history_records INDEXED BY history_records_thread_kind_created
                 WHERE thread_id=t.id AND kind='activity'
                   AND CASE WHEN json_valid(payload) THEN json_extract(payload,'$.type') END='thread_control'
             )
           )
          WHERE down.depth > 0
          ORDER BY CASE
            WHEN t.status='running' THEN 0
            WHEN t.blocked!=0 AND t.status!='failed' THEN 1
            ELSE 2
          END,down.depth,t.updated_at DESC,t.id"
    ))?;
    let rows = statement.query_map(params![root_id, depth], |row| {
        let input_tokens: i64 = row.get(9)?;
        let output_tokens: i64 = row.get(10)?;
        let cached_tokens: i64 = row.get(11)?;
        let missing_cache_requests: i64 = row.get(12)?;
        let status: String = row.get(3)?;
        let blocked = row.get::<_, i64>(4)? != 0;
        let boundary_kind: Option<String> = row.get(15)?;
        let boundary_action: Option<String> = row.get(16)?;
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, i64>(2)?,
            node_status(
                &status,
                blocked,
                boundary_kind.as_deref(),
                boundary_action.as_deref(),
            )
            .to_owned(),
            status,
            blocked,
            row.get::<_, Option<i64>>(5)?,
            row.get::<_, i64>(6)?,
            row.get::<_, String>(7)?,
            row.get::<_, String>(8)?,
            ThreadUsage {
                input_tokens,
                output_tokens,
                total_tokens: input_tokens.saturating_add(output_tokens),
                cached_tokens,
                cache_hit_rate: (input_tokens > 0 && missing_cache_requests == 0)
                    .then_some(cached_tokens as f64 / input_tokens as f64),
                cost_usd_nanos: row.get(13)?,
                cost_settled_requests: row.get(14)?,
            },
        ))
    })?;
    let mut branches: Vec<BranchRow> = Vec::new();
    let mut truncated = false;
    for row in rows {
        if branches.len() == MAX_TREE_NODES {
            truncated = true;
            break;
        }
        branches.push(row?);
    }
    // One aggregate for the whole branch, folded up in memory: a per-node query
    // would be one audit scan per row, and a person opening a branch with ten
    // children would pay for ten.
    let own = branch_spend(connection, root_id)?;
    let children = child_counts(connection, root_id)?;
    let mut subtree: HashMap<String, i64> = own
        .iter()
        .map(|(id, (_, nanos))| (id.clone(), *nanos))
        .collect();
    for (id, (_, nanos)) in own.iter() {
        let mut cursor = own.get(id).and_then(|(parent, _)| parent.clone());
        for _ in 0..=MAX_DEPTH {
            let Some(ancestor) = cursor else { break };
            let Some(total) = subtree.get_mut(&ancestor) else {
                break;
            };
            *total += nanos;
            cursor = own.get(&ancestor).and_then(|(parent, _)| parent.clone());
        }
    }
    let nodes = branches
        .into_iter()
        .map(
            |(
                id,
                title,
                depth,
                display_status,
                status,
                blocked,
                budget,
                updated_at,
                model,
                reasoning_effort,
                usage,
            )| {
                TreeNode {
                    subtree_spent_usd: usd(subtree.get(&id).copied().unwrap_or(0)),
                    children: children.get(&id).copied().unwrap_or(0),
                    thread_id: id,
                    title,
                    depth,
                    status,
                    blocked,
                    display_status,
                    usage,
                    model,
                    reasoning_effort,
                    budget_usd: budget.filter(|nanos| *nanos > 0).map(usd),
                    updated_at,
                }
            },
        )
        .collect();
    Ok(TreeView {
        pool: pool(connection, root_id)?,
        nodes,
        truncated,
    })
}

/// Own settled spend and parent, per Thread, for one branch.
fn branch_spend(
    connection: &Connection,
    root_id: &str,
) -> Result<HashMap<String, (Option<String>, i64)>, ApiError> {
    let mut statement = connection.prepare(
        "WITH RECURSIVE sub(id) AS MATERIALIZED (
           SELECT id FROM threads WHERE id=?1
           UNION ALL SELECT t.id FROM sub JOIN threads t ON t.parent_thread_id=sub.id
         )
         SELECT s.id,t.parent_thread_id,COALESCE(SUM(a.cost_usd_nanos),0)
           FROM sub s CROSS JOIN threads t ON t.id=s.id
           LEFT JOIN reasoning_audits a ON a.thread_id=s.id
          GROUP BY s.id,t.parent_thread_id",
    )?;
    let rows = statement.query_map([root_id], |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, Option<String>>(1)?,
            row.get::<_, i64>(2)?,
        ))
    })?;
    let mut spend = HashMap::new();
    for row in rows {
        let (id, parent, nanos) = row?;
        spend.insert(id, (parent, nanos));
    }
    Ok(spend)
}

fn child_counts(connection: &Connection, root_id: &str) -> Result<HashMap<String, i64>, ApiError> {
    let mut statement = connection.prepare(
        "WITH RECURSIVE sub(id) AS (
           SELECT id FROM threads WHERE id=?1
           UNION ALL SELECT t.id FROM sub JOIN threads t ON t.parent_thread_id=sub.id
         )
         SELECT parent_thread_id,COUNT(*) FROM threads
          WHERE parent_thread_id IN (SELECT id FROM sub) GROUP BY parent_thread_id",
    )?;
    let rows = statement.query_map([root_id], |row| {
        Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))
    })?;
    let mut counts = HashMap::new();
    for row in rows {
        let (id, count) = row?;
        counts.insert(id, count);
    }
    Ok(counts)
}

/// The last thing a Thread said in its newest turn, which is what it was asked
/// to deliver.
///
/// The response snapshot is the first place to look, but it is only what one
/// request returned: a turn that ended in a tool call, a stop, or a request the
/// store never finished leaves a snapshot without text even after the Thread has
/// spoken. History is the canonical store — it is what the conversation renders
/// — so the newest message of the current turn is the fallback.
pub(super) fn answer(connection: &Connection, thread_id: &str) -> Result<(String, bool), ApiError> {
    let mut text = load_thread_response(connection, thread_id)?
        .and_then(|stored| serde_json::to_value(&stored.response).ok())
        .and_then(|value| response_text(&value))
        .unwrap_or_default();
    if text.trim().is_empty() {
        text = last_turn_message(connection, thread_id)?;
    }
    if text.chars().count() > MAX_ANSWER_CHARS {
        let mut clipped = text.chars().take(MAX_ANSWER_CHARS).collect::<String>();
        clipped.push('…');
        return Ok((clipped, true));
    }
    Ok((text, false))
}

/// The newest message the Thread wrote in its current turn, read from history;
/// empty when the turn produced no message at all.
///
/// A message is not a delivery just because it is the newest one. When the turn
/// still owed notes, the runtime answered that message with a
/// `notes_continuation` hand-back and the Thread went on working: the runtime's
/// own record says the turn was not over, so that message was narration inside
/// it. A Thread stopped right there never delivered anything, and handing its
/// last narration back as the conclusion tells the parent a deliverable exists
/// when none does — that is how a child Thread reported a "round 5" of a task
/// nobody had given it. The exclusion is exactly that record: a turn that ends
/// on a tool call still delivers the message it wrote.
fn last_turn_message(connection: &Connection, thread_id: &str) -> Result<String, ApiError> {
    let payload: Option<String> = connection
        .query_row(
            "SELECT payload FROM history_records h
              WHERE h.thread_id=?1 AND h.kind='response_output' AND json_valid(h.payload)
                AND json_extract(h.payload,'$.type')='message'
                AND h.id > COALESCE((SELECT MAX(id) FROM history_records
                                      WHERE thread_id=?1 AND kind='input'),0)
                AND NOT EXISTS (SELECT 1 FROM history_records o
                                 WHERE o.thread_id=?1 AND o.id>h.id AND o.kind='activity'
                                   AND json_valid(o.payload)
                                   AND json_extract(o.payload,'$.type') IN ('notes_continuation','children_continuation'))
              ORDER BY h.id DESC LIMIT 1",
            [thread_id],
            |row| row.get(0),
        )
        .optional()?;
    let Some(payload) = payload else {
        return Ok(String::new());
    };
    let item: Value = serde_json::from_str(&payload).unwrap_or(Value::Null);
    Ok(response_text(&json!({ "output": [item] })).unwrap_or_default())
}

/// Why a settled Thread had no message to hand back.
///
/// A Thread stopped by its budget, or waiting on a person, stops on purpose and
/// says nothing; a parent that reads only an empty `answer` cannot tell that
/// from a Thread that failed. The record the stop wrote says which it was, and
/// the difference decides what the parent does next: raise a slice, ask the
/// person, or retry.
pub(super) fn empty_answer(
    connection: &Connection,
    thread_id: &str,
    status: &str,
    blocked: bool,
) -> Result<Value, ApiError> {
    let budget: Option<String> = connection
        .query_row(
            "SELECT json_extract(payload,'$.content') FROM history_records
              WHERE thread_id=? AND kind='activity' AND json_valid(payload)
                AND json_type(payload,'$.budget_usd_nanos')='integer'
              ORDER BY id DESC LIMIT 1",
            [thread_id],
            |row| row.get(0),
        )
        .optional()?;
    Ok(match (blocked, budget, status) {
        (true, Some(content), _) => json!({ "kind": "budget", "detail": content }),
        (true, None, _) => json!({
            "kind": "blocked",
            "detail": "the Thread is waiting on a person and left no message"
        }),
        (false, _, "failed") => json!({
            "kind": "failed",
            "detail": "the turn failed before it produced a message"
        }),
        _ => json!({
            "kind": "no-message",
            "detail": "the last turn ended without a message"
        }),
    })
}

/// One Thread as the tools report it: the live row, not the list projection.
fn state_of(connection: &Connection, thread_id: &str) -> Result<(String, bool, i64), ApiError> {
    connection
        .query_row(
            "SELECT status,blocked,updated_at FROM threads WHERE id=?",
            [thread_id],
            |row| Ok((row.get(0)?, row.get::<_, i64>(1)? != 0, row.get(2)?)),
        )
        .optional()?
        .ok_or_else(|| ApiError::not_found("thread not found"))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct CreateThreadArguments {
    task: String,
    #[serde(default)]
    title: Option<String>,
    /// Dollars. Omitted leaves the child without a ceiling of its own.
    #[serde(default)]
    budget_usd: Option<f64>,
    /// Start the child from this saved settings preset instead of the account
    /// default. Naming settings as well overrides the preset field by field.
    #[serde(default)]
    preset: Option<String>,
    #[serde(default)]
    settings: Option<ChildSettings>,
    #[serde(default)]
    detached: bool,
}

/// The Thread settings a parent may name for its child. Everything omitted
/// follows the account default, exactly as it does for a Thread a person
/// starts: the parent's own settings are never copied, because a child is a
/// different job and inheriting a model or a Manual list by accident is how a
/// subcontract quietly becomes a different task.
#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ChildSettings {
    /// Model the child runs on; omitted keeps the parent's model.
    #[serde(default)]
    model: Option<String>,
    #[serde(default)]
    reasoning_effort: Option<String>,
    #[serde(default)]
    initial_manual_ids: Option<Vec<String>>,
    #[serde(default)]
    max_loaded_manuals: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListThreadTreeArguments {
    #[serde(default)]
    thread_id: Option<String>,
    #[serde(default)]
    depth: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct WaitThreadArguments {
    #[serde(default)]
    thread_ids: Option<Vec<String>>,
    // COMPATIBILITY: Threads started before v0.9.33 may still call
    // `wait_for_thread` with the old single `thread_id` argument seen earlier
    // in their context. Owner: cybion controller. Remove once no live Thread
    // predates v0.9.33 (verify via zero `wait_for_thread` calls using
    // `thread_id` in `history_records` over 30 days).
    #[serde(default)]
    thread_id: Option<String>,
    #[serde(default)]
    timeout_seconds: Option<u64>,
}

pub(super) fn clamp_wait_seconds(timeout_seconds: Option<u64>) -> u64 {
    timeout_seconds
        .unwrap_or(DEFAULT_WAIT_SECONDS)
        .clamp(1, MAX_WAIT_SECONDS)
}

fn parse_wait_targets(arguments: &WaitThreadArguments) -> Result<Vec<String>, ApiError> {
    let raw = match (&arguments.thread_ids, &arguments.thread_id) {
        (Some(_), Some(_)) => {
            return Err(ApiError::bad_request(
                "wait_for_thread accepts thread_ids, not both thread_ids and thread_id",
            ));
        }
        (Some(ids), None) => ids.clone(),
        (None, Some(id)) => vec![id.clone()],
        (None, None) => {
            return Err(ApiError::bad_request("wait_for_thread requires thread_ids"));
        }
    };
    if raw.is_empty() || raw.len() > MAX_WAIT_THREADS {
        return Err(ApiError::bad_request(format!(
            "thread_ids must contain between 1 and {MAX_WAIT_THREADS} thread IDs"
        )));
    }
    let mut targets = Vec::with_capacity(raw.len());
    let mut seen = HashSet::with_capacity(raw.len());
    for id in raw {
        let valid = super::thread_id(&id)?;
        if seen.insert(valid.clone()) {
            targets.push(valid);
        }
    }
    Ok(targets)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ControlThreadArguments {
    thread_id: String,
    action: String,
    #[serde(default)]
    text: Option<String>,
    #[serde(default)]
    budget_usd: Option<f64>,
}

/// Dollars from a tool call, in nanodollars. The tool surface speaks dollars
/// because a model writing `2000000000` is a mistake waiting to happen and the
/// conversion belongs in exactly one place.
fn slice_usd_nanos(value: f64) -> Result<i64, ApiError> {
    if !value.is_finite() || value < 0.0 {
        return Err(ApiError::bad_request(
            "budget_usd must be a positive amount of dollars",
        ));
    }
    let nanos = (value * 1_000_000_000.0).round();
    if nanos > MAX_BUDGET_USD_NANOS as f64 {
        return Err(ApiError::bad_request(
            "budget_usd must be at most 10000 dollars",
        ));
    }
    Ok(nanos as i64)
}

/// Enqueues a child's turn so its durable `status='running'` row and input
/// record are committed before the tool returns to the parent, while the turn
/// itself runs on its own spawned task.
///
/// `Box::pin` breaks the recursive future cycle between `process_request` and
/// the tools that launch another Thread without opening a race window where the
/// parent finishes before the child is marked `running`.
fn start(
    state: AppState,
    user: User,
    thread_id: String,
    input: Value,
) -> tokio::task::JoinHandle<Result<RequestView, ApiError>> {
    tokio::spawn(async move { enqueue_request(state, user, thread_id, input).await })
}

fn start_continue(
    state: AppState,
    user: User,
    thread_id: String,
) -> tokio::task::JoinHandle<Result<RequestView, ApiError>> {
    tokio::spawn(async move {
        thread_controls::enqueue(
            state,
            user,
            thread_id,
            thread_controls::RequestInput::Continue,
        )
        .await
    })
}

pub(super) async fn create_tool_output(
    state: &AppState,
    user: &User,
    thread_id: &str,
    input: &str,
) -> Result<Value, ApiError> {
    let arguments: CreateThreadArguments = serde_json::from_str(input).map_err(|error| {
        ApiError::bad_request(format!("create_thread arguments are invalid: {error}"))
    })?;
    let settings = arguments.settings.unwrap_or(ChildSettings {
        model: None,
        reasoning_effort: None,
        initial_manual_ids: None,
        max_loaded_manuals: None,
    });
    // A model may be named on its own: the child keeps its parent's endpoint
    // unless the caller names one this account really has. The endpoint is
    // plumbing the parent already answered, so nothing here makes the caller
    // repeat it.
    let budget_usd_nanos = arguments.budget_usd.map(slice_usd_nanos).transpose()?;
    let task = input_message(arguments.task, Vec::new(), Vec::new())?;
    if arguments.detached {
        let caller = thread_id.to_owned();
        user_db(state, user, false, move |connection| {
            require_workspace_control(connection, &caller)
        })
        .await?;
    }
    let origin = if arguments.detached {
        ThreadOrigin::Web
    } else {
        ThreadOrigin::Child {
            parent_thread_id: thread_id.to_owned(),
        }
    };
    let child = create_thread_for(
        state,
        user,
        CreateThreadInput {
            search_model: None,
            title: arguments.title,
            external_ref: None,
            model: settings.model,
            reasoning_effort: settings.reasoning_effort,
            service_tier_fast: None,
            initial_manual_ids: settings.initial_manual_ids,
            context_budget_tokens: None,
            minimal_mode: None,
            // INVARIANT: Threads created by another Thread never inherit workspace control.
            workspace_control: Some(false),
            image_generation_model: None,
            max_loaded_manuals: settings.max_loaded_manuals,
            audio_transcription_model: None,
            budget_usd_nanos,
            preset: arguments.preset,
        },
        origin,
    )
    .await?;
    let child_id = child.id.clone();
    start(state.clone(), user.clone(), child_id.clone(), task)
        .await
        .map_err(|error| {
            ApiError::internal(format!("child Thread start task failed: {error}"))
        })??;
    let parent = thread_id.to_owned();
    let pool = user_db(state, user, false, move |connection| {
        pool(connection, &parent)
    })
    .await?;
    let output = json!({
        "thread_id": child_id,
        "title": child.title,
        "model": child.model,
        "budget_usd": budget_usd_nanos.map(usd),
        "detached": arguments.detached,
        "started": true,
        // The pool comes back with every grant, so a parent never has to do the
        // arithmetic itself or spend a read to learn what it has left.
        "parent": pool,
    });
    Ok(output)
}

pub(super) async fn list_tool_output(
    state: &AppState,
    user: &User,
    thread_id: &str,
    input: &str,
) -> Result<Value, ApiError> {
    let caller = thread_id.to_owned();
    let arguments: ListThreadTreeArguments = serde_json::from_str(input).map_err(|error| {
        ApiError::bad_request(format!("list_thread_tree arguments are invalid: {error}"))
    })?;
    let depth = arguments.depth.unwrap_or(DEFAULT_TREE_DEPTH);
    if !(1..=MAX_TREE_DEPTH).contains(&depth) {
        return Err(ApiError::bad_request(format!(
            "depth must be between 1 and {MAX_TREE_DEPTH}"
        )));
    }
    let root = match arguments.thread_id {
        Some(id) => super::thread_id(&id)?,
        None => caller.clone(),
    };
    let tree = user_db(state, user, false, move |connection| {
        if root != caller {
            require_below(connection, &caller, &root)?;
        }
        tree(connection, &root, depth)
    })
    .await?;
    serde_json::to_value(tree).map_err(ApiError::internal)
}

pub(super) async fn wait_tool_output(
    state: &AppState,
    user: &User,
    thread_id: &str,
    input: &str,
    cancellation: &mut watch::Receiver<bool>,
) -> Result<Value, ApiError> {
    if *cancellation.borrow() {
        return Err(ApiError::cancelled());
    }
    let caller = thread_id.to_owned();
    let arguments: WaitThreadArguments = serde_json::from_str(input).map_err(|error| {
        ApiError::bad_request(format!("wait_for_thread arguments are invalid: {error}"))
    })?;
    let targets = parse_wait_targets(&arguments)?;
    let seconds = clamp_wait_seconds(arguments.timeout_seconds);
    user_db(state, user, false, {
        let targets = targets.clone();
        move |connection| {
            for target in &targets {
                require_manageable(connection, &caller, target)?;
            }
            Ok(())
        }
    })
    .await?;

    // Subscribe before the first DB probe so a settlement racing the probe is
    // still delivered on `events` rather than waiting for the fallback tick.
    let mut events = state.thread_events.subscribe();
    let target_set: HashSet<String> = targets.iter().cloned().collect();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(seconds);
    let mut fallback = tokio::time::interval(WAIT_FALLBACK_TICK);
    fallback.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    fallback.tick().await;
    let mut watch_cancel = true;
    let mut events_open = true;

    loop {
        if *cancellation.borrow() {
            return Err(ApiError::cancelled());
        }
        let states = user_db(state, user, false, {
            let targets = targets.clone();
            move |connection| {
                let mut rows = Vec::with_capacity(targets.len());
                for id in &targets {
                    let (status, blocked, _) = state_of(connection, id)?;
                    rows.push((id.clone(), status, blocked));
                }
                Ok(rows)
            }
        })
        .await?;
        let any_ready = states
            .iter()
            .any(|(_, status, blocked)| status != "running" || *blocked);
        if any_ready || tokio::time::Instant::now() >= deadline {
            let timed_out = !any_ready;
            let (settled, running) = user_db(state, user, false, move |connection| {
                let mut settled = Vec::new();
                let mut running = Vec::new();
                for (id, status, blocked) in states {
                    if status != "running" || blocked {
                        let (text, clipped) = answer(connection, &id)?;
                        let empty = if text.trim().is_empty() {
                            Some(empty_answer(connection, &id, &status, blocked)?)
                        } else {
                            None
                        };
                        let spend = pool(connection, &id)?;
                        let mut entry = json!({
                            "thread_id": id,
                            "status": status,
                            "blocked": blocked,
                            "spent_usd": spend.subtree_spent_usd,
                            "answer": text,
                            "answer_truncated": clipped,
                        });
                        // An empty answer is a fact about the turn, not a
                        // delivery: name the stop that left it empty so the
                        // parent does not have to guess.
                        if let Some(empty) = empty {
                            entry["empty_answer"] = empty;
                        }
                        settled.push(entry);
                    } else {
                        let summary = load_thread(connection, &id)?.running_summary;
                        running.push(json!({
                            "thread_id": id,
                            "status": status,
                            "running_summary": summary,
                        }));
                    }
                }
                Ok((settled, running))
            })
            .await?;
            return Ok(json!({
                "timed_out": timed_out,
                "settled": settled,
                "running": running,
            }));
        }

        loop {
            tokio::select! {
                changed = cancellation.changed(), if watch_cancel => match changed {
                    Ok(()) if *cancellation.borrow() => return Err(ApiError::cancelled()),
                    Ok(()) => {}
                    Err(_) => watch_cancel = false,
                },
                _ = tokio::time::sleep_until(deadline) => break,
                _ = fallback.tick() => break,
                recv = events.recv(), if events_open => match recv {
                    Ok((uid, tid)) if uid == user.id && target_set.contains(&tid) => break,
                    Ok(_) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => break,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => events_open = false,
                },
            }
        }
    }
}

pub(super) async fn control_tool_output(
    state: &AppState,
    user: &User,
    thread_id: &str,
    input: &str,
) -> Result<Value, ApiError> {
    let caller = thread_id.to_owned();
    let arguments: ControlThreadArguments = serde_json::from_str(input).map_err(|error| {
        ApiError::bad_request(format!("control_thread arguments are invalid: {error}"))
    })?;
    let target = super::thread_id(&arguments.thread_id)?;
    let via_workspace = user_db(state, user, false, {
        let target = target.clone();
        move |connection| require_manageable(connection, &caller, &target)
    })
    .await?;
    match arguments.action.as_str() {
        "message" => {
            let text = arguments
                .text
                .ok_or_else(|| ApiError::bad_request("message needs text"))?;
            // An input record is what a person speaking writes, and it is what
            // clears a block: the parent is the other principal a blocked child
            // may be waiting on.
            start(
                state.clone(),
                user.clone(),
                target.clone(),
                input_message(text, Vec::new(), Vec::new())?,
            )
            .await
            .map_err(|error| {
                ApiError::internal(format!("child Thread message task failed: {error}"))
            })??;
        }
        "continue" => {
            let id = target.clone();
            user_db(state, user, false, move |connection| {
                let target_thread = load_thread(connection, &id)?;
                if target_thread.status == "running" {
                    return Err(ApiError::conflict("stop the current request first"));
                }
                latest_protocol_record_id(connection, &id)?;
                Ok(())
            })
            .await?;
            start_continue(state.clone(), user.clone(), target.clone())
                .await
                .map_err(|error| {
                    ApiError::internal(format!("managed Thread continue task failed: {error}"))
                })??;
        }
        "top_up" => {
            let nanos = slice_usd_nanos(
                arguments
                    .budget_usd
                    .ok_or_else(|| ApiError::bad_request("top_up needs budget_usd"))?,
            )?;
            let id = target.clone();
            user_db(state, user, true, move |connection| {
                allot_or_set_root_budget(connection, &id, Some(nanos), via_workspace)
            })
            .await?;
        }
        "stop" => {
            let id = target.clone();
            let was_running = user_db(state, user, false, move |connection| {
                Ok(state_of(connection, &id)?.0 == "running")
            })
            .await?;
            thread_controls::cancel_for(state, user, target.clone()).await?;
            // Stopping a blocked child dismisses it cleanly: clear its block so
            // the parent is no longer held by a child it explicitly dismissed,
            // and record a cancel boundary when it was already idle so its
            // display status reads `stopped` rather than `completed`.
            let id = target.clone();
            let cleared_block = user_db(state, user, true, move |connection| {
                let tx = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
                let (_, is_blocked, _) = state_of(&tx, &id)?;
                if !is_blocked {
                    tx.commit()?;
                    return Ok(false);
                }
                blocked::clear_on_parent_action(&tx, &id)?;
                if !was_running {
                    thread_controls::control_record(&tx, &id, "cancel")?;
                    tx.execute(
                        "UPDATE threads SET updated_at=? WHERE id=?",
                        params![now(), &id],
                    )?;
                }
                tx.commit()?;
                Ok(true)
            })
            .await?;
            if cleared_block {
                state.notify_thread_settled(user, &target);
            }
        }
        other => {
            return Err(ApiError::bad_request(format!(
                "action must be message, continue, top_up or stop, not {other}"
            )));
        }
    }
    let id = target.clone();
    let (status, blocked, _) = user_db(state, user, false, move |connection| {
        state_of(connection, &id)
    })
    .await?;
    let id = target.clone();
    let child = user_db(state, user, false, move |connection| pool(connection, &id)).await?;
    let caller = thread_id.to_owned();
    let parent = user_db(state, user, false, move |connection| {
        pool(connection, &caller)
    })
    .await?;
    Ok(json!({
        "thread_id": target,
        "status": status,
        "blocked": blocked,
        "budget_usd": child.budget_usd,
        "subtree_spent_usd": child.subtree_spent_usd,
        "parent": parent,
    }))
}

/// Rewrites one child's slice, within what its parent has left. The old slice
/// comes back into the parent's pool first, so raising and lowering both speak
/// the same language: a slice is a promise the parent may re-cut.
fn allot(
    connection: &mut Connection,
    child_id: &str,
    budget_usd_nanos: Option<i64>,
) -> Result<(), ApiError> {
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let child = load_thread(&transaction, child_id)?;
    let parent_id = child
        .parent_thread_id
        .clone()
        .ok_or_else(|| ApiError::bad_request("a root Thread has no slice to change"))?;
    let parent = load_thread(&transaction, &parent_id)?;
    let ceiling = effective_budget(&parent);
    let slice = budget_usd_nanos.unwrap_or(0);
    if ceiling > 0 && slice > 0 {
        let spent = subtree_spent(&transaction, &parent_id)?;
        let promised = allotted(&transaction, &parent_id)? - child.budget_usd_nanos.max(0);
        if spent + promised + slice > ceiling {
            return Err(ApiError::conflict(format!(
                "this Thread can offer {} more: {} is settled, {} is promised to its other children, \
                 and its own ceiling is {}",
                dollars(ceiling.saturating_sub(spent + promised)),
                dollars(spent),
                dollars(promised),
                dollars(ceiling),
            )));
        }
    }
    transaction.execute(
        "UPDATE threads SET budget_usd_nanos=?,updated_at=? WHERE id=?",
        params![slice, now(), child_id],
    )?;
    // A larger slice is an answer to a child stopped on its ceiling, so it also
    // lifts the block — the parent is a principal, never a kernel event.
    if budget_usd_nanos.is_some_and(|nanos| nanos > child.usage.cost_usd_nanos) {
        blocked::clear_on_parent_action(&transaction, child_id)?;
    }
    transaction.commit()?;
    Ok(())
}

fn allot_or_set_root_budget(
    connection: &mut Connection,
    target_id: &str,
    budget_usd_nanos: Option<i64>,
    allow_root: bool,
) -> Result<(), ApiError> {
    let is_root: bool = connection
        .query_row(
            "SELECT parent_thread_id IS NULL FROM threads WHERE id=?",
            [target_id],
            |row| row.get::<_, i64>(0),
        )
        .optional()?
        .ok_or_else(|| ApiError::not_found("thread not found"))?
        != 0;
    if !is_root {
        return allot(connection, target_id, budget_usd_nanos);
    }
    if !allow_root {
        return Err(ApiError::bad_request(
            "a root Thread has no slice to change",
        ));
    }
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let target = load_thread(&transaction, target_id)?;
    let ceiling = budget_usd_nanos.unwrap_or(0);
    transaction.execute(
        "UPDATE threads SET budget_usd_nanos=?,updated_at=? WHERE id=?",
        params![ceiling, now(), target_id],
    )?;
    if ceiling == 0 || ceiling > target.subtree_usage.cost_usd_nanos {
        blocked::clear_on_parent_action(&transaction, target_id)?;
    }
    transaction.commit()?;
    Ok(())
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ListWorkspaceThreadsArguments {
    #[serde(default)]
    status: Option<String>,
    #[serde(default)]
    limit: Option<i64>,
    #[serde(default)]
    include_archived: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ReadThreadArguments {
    thread_id: String,
    #[serde(default)]
    limit: Option<i64>,
}

fn truncate_text(input: &str, max_chars: usize) -> String {
    let trimmed = input.trim();
    if trimmed.chars().count() <= max_chars {
        return trimmed.to_owned();
    }
    let mut out: String = trimmed.chars().take(max_chars).collect();
    out.push('…');
    out
}

fn extract_readable_message(kind: &str, payload: &Value) -> Option<(String, String)> {
    match kind {
        "input" => {
            if let Some(text) = payload.get("content").and_then(Value::as_str) {
                return Some(("user".to_owned(), truncate_text(text, 800)));
            }
            if let Some(parts) = payload.get("content").and_then(Value::as_array) {
                let mut chunks = Vec::new();
                for part in parts {
                    if let Some(text) = part.get("text").and_then(Value::as_str) {
                        chunks.push(text);
                    } else if let Some(transcript) = part.get("transcript").and_then(Value::as_str)
                    {
                        chunks.push(transcript);
                    }
                }
                if !chunks.is_empty() {
                    return Some(("user".to_owned(), truncate_text(&chunks.join(" "), 800)));
                }
            }
            None
        }
        "response_output" => {
            if payload.get("type").and_then(Value::as_str) != Some("message") {
                return None;
            }
            let text = response_text(&json!({ "output": [payload] }))?;
            if text.trim().is_empty() {
                return None;
            }
            Some(("assistant".to_owned(), truncate_text(&text, 800)))
        }
        _ => None,
    }
}

pub(super) async fn list_workspace_tool_output(
    state: &AppState,
    user: &User,
    thread_id: &str,
    input: &str,
) -> Result<Value, ApiError> {
    let caller = thread_id.to_owned();
    let arguments: ListWorkspaceThreadsArguments =
        serde_json::from_str(input).map_err(|error| {
            ApiError::bad_request(format!(
                "list_workspace_threads arguments are invalid: {error}"
            ))
        })?;
    let status_filter = arguments
        .status
        .as_deref()
        .unwrap_or("all")
        .trim()
        .to_owned();
    if !matches!(
        status_filter.as_str(),
        "all" | "running" | "blocked" | "idle" | "failed"
    ) {
        return Err(ApiError::bad_request(
            "status must be all, running, blocked, idle, or failed",
        ));
    }
    let limit = arguments.limit.unwrap_or(20).clamp(1, 50);
    let include_archived = arguments.include_archived;

    let rows = user_db(state, user, false, move |connection| {
        require_workspace_control(connection, &caller)?;
        let mut statement = connection.prepare(
            "SELECT id, title, status, blocked, parent_thread_id, model, workspace_control, archived_at, updated_at
             FROM threads
             WHERE (?1 != 0 OR archived_at IS NULL)
             ORDER BY CASE
               WHEN status='running' THEN 0
               WHEN blocked!=0 AND status!='failed' THEN 1
               ELSE 2
             END, updated_at DESC, id
             LIMIT 100",
        )?;
        let raw = statement
            .query_map([include_archived as i64], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, i64>(3)? != 0,
                    row.get::<_, Option<String>>(4)?,
                    row.get::<_, String>(5)?,
                    row.get::<_, i64>(6)? != 0,
                    row.get::<_, Option<i64>>(7)?,
                    row.get::<_, i64>(8)?,
                ))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;

        let mut threads = Vec::new();
        for (id, title, status, blocked, parent_thread_id, model, workspace_control, archived_at, updated_at) in raw {
            let display_status = if status == "running" {
                "running"
            } else if blocked && status != "failed" {
                "blocked"
            } else {
                status.as_str()
            };
            let matches = match status_filter.as_str() {
                "all" => true,
                "blocked" => blocked && status != "failed",
                other => status == other,
            };
            if !matches {
                continue;
            }
            let (preview, _) = answer(connection, &id)?;
            threads.push(json!({
                "thread_id": id,
                "title": title,
                "status": status,
                "display_status": display_status,
                "blocked": blocked,
                "parent_thread_id": parent_thread_id,
                "model": model,
                "workspace_control": workspace_control,
                "archived": archived_at.is_some(),
                "is_self": id == caller,
                "latest_preview": truncate_text(&preview, 200),
                "updated_at": updated_at,
            }));
            if threads.len() >= limit as usize {
                break;
            }
        }
        Ok(threads)
    })
    .await?;

    Ok(json!({
        "threads": rows,
    }))
}

pub(super) async fn read_thread_tool_output(
    state: &AppState,
    user: &User,
    thread_id: &str,
    input: &str,
) -> Result<Value, ApiError> {
    let caller = thread_id.to_owned();
    let arguments: ReadThreadArguments = serde_json::from_str(input).map_err(|error| {
        ApiError::bad_request(format!("read_thread arguments are invalid: {error}"))
    })?;
    let target = super::thread_id(&arguments.thread_id)?;
    let limit = arguments.limit.unwrap_or(8).clamp(1, 20);

    user_db(state, user, false, move |connection| {
        require_workspace_control(connection, &caller)?;
        let thread = load_thread(connection, &target)?;
        let (final_answer, truncated) = answer(connection, &target)?;
        let spend = pool(connection, &target)?;

        let mut statement = connection.prepare(
            "SELECT kind, payload, created_at
             FROM history_records
             WHERE thread_id=? AND kind IN ('input','response_output')
             ORDER BY id DESC
             LIMIT 60",
        )?;
        let raw_records = statement
            .query_map([&target], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                ))
            })?
            .collect::<std::result::Result<Vec<_>, _>>()?;

        let mut messages = Vec::new();
        for (kind, payload_str, created_at) in raw_records {
            if let Ok(payload) = serde_json::from_str::<Value>(&payload_str)
                && let Some((role, text)) = extract_readable_message(&kind, &payload)
            {
                messages.push(json!({
                    "role": role,
                    "text": text,
                    "created_at": created_at,
                }));
                if messages.len() >= limit as usize {
                    break;
                }
            }
        }
        messages.reverse();

        Ok(json!({
            "thread_id": thread.id,
            "title": thread.title,
            "status": thread.status,
            "display_status": thread.display_status,
            "blocked": thread.display_status == "blocked",
            "parent_thread_id": thread.parent_thread_id,
            "model": thread.model,
            "reasoning_effort": thread.reasoning_effort,
            "workspace_control": thread.workspace_control,
            "budget_usd": spend.budget_usd,
            "subtree_spent_usd": spend.subtree_spent_usd,
            "answer": final_answer,
            "answer_truncated": truncated,
            "recent_messages": messages,
            "updated_at": thread.updated_at,
        }))
    })
    .await
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum ChildFollowUp {
    /// No unfinished direct children require follow-up (or this Thread is
    /// already blocked or exempt as the Voice Desk master Thread).
    Done,
    /// Keep the parent running with this runtime nudge injected into the next
    /// request tail.
    Continue(String),
    /// Direct children remained blocked across the maximum follow-up reminders,
    /// so the kernel blocked this parent Thread and recorded the escalation.
    AutoBlocked(String),
}

struct DirectChildRow {
    id: String,
    title: String,
    status: String,
    blocked: bool,
}

struct DirectChildDetail {
    id: String,
    title: String,
    status: String,
    blocked: bool,
    spent_usd: f64,
    answer: String,
    empty_reason: Option<String>,
    running_summary: Option<String>,
}

fn is_voice_master_thread(connection: &Connection, thread_id: &str) -> Result<bool, ApiError> {
    let master_id: Option<String> = connection
        .query_row(
            "SELECT master_thread_id FROM voice_settings WHERE id=1",
            [],
            |row| row.get(0),
        )
        .optional()?;
    Ok(master_id.as_deref() == Some(thread_id))
}

/// True when `thread_id` (not being the Voice Desk master Thread) has at least
/// one direct child that is still running or blocked.
///
/// Used both by `save_response_state` (to avoid prematurely marking the parent
/// `idle` and notifying its own ancestors) and by the turn follow-up gate.
pub(super) fn has_unfinished_direct_children(
    connection: &Connection,
    thread_id: &str,
) -> Result<bool, ApiError> {
    if is_voice_master_thread(connection, thread_id)? {
        return Ok(false);
    }
    Ok(connection.query_row(
        "SELECT EXISTS(
            SELECT 1 FROM threads
             WHERE parent_thread_id=?1
               AND (status='running' OR (blocked!=0 AND status!='failed'))
         )",
        [thread_id],
        |row| row.get::<_, i64>(0),
    )? != 0)
}

fn direct_children(
    connection: &Connection,
    parent_id: &str,
) -> Result<Vec<DirectChildRow>, ApiError> {
    let mut statement = connection.prepare(
        "SELECT id, title, status, blocked
           FROM threads
          WHERE parent_thread_id=?1
          ORDER BY created_at ASC, id ASC",
    )?;
    let rows = statement
        .query_map([parent_id], |row| {
            Ok(DirectChildRow {
                id: row.get(0)?,
                title: row.get(1)?,
                status: row.get(2)?,
                blocked: row.get::<_, i64>(3)? != 0,
            })
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(rows)
}

fn child_detail(
    connection: &Connection,
    row: &DirectChildRow,
) -> Result<DirectChildDetail, ApiError> {
    if row.status == "running" {
        let running_summary = load_thread(connection, &row.id)?.running_summary;
        let spend = pool(connection, &row.id)?;
        return Ok(DirectChildDetail {
            id: row.id.clone(),
            title: row.title.clone(),
            status: row.status.clone(),
            blocked: row.blocked,
            spent_usd: spend.subtree_spent_usd,
            answer: String::new(),
            empty_reason: None,
            running_summary,
        });
    }
    let (raw_answer, _) = answer(connection, &row.id)?;
    let empty_reason = if raw_answer.trim().is_empty() {
        let empty = empty_answer(connection, &row.id, &row.status, row.blocked)?;
        let kind = empty["kind"].as_str().unwrap_or("unknown");
        let detail = empty["detail"].as_str().unwrap_or("");
        Some(if detail.is_empty() {
            kind.to_owned()
        } else {
            format!("{kind}: {detail}")
        })
    } else {
        None
    };
    let spend = pool(connection, &row.id)?;
    Ok(DirectChildDetail {
        id: row.id.clone(),
        title: row.title.clone(),
        status: row.status.clone(),
        blocked: row.blocked,
        spent_usd: spend.subtree_spent_usd,
        answer: truncate_text(&raw_answer, CHILD_FOLLOW_UP_ANSWER_CHARS),
        empty_reason,
        running_summary: None,
    })
}

fn blocked_follow_ups(
    connection: &Connection,
    thread_id: &str,
    input_record_id: i64,
) -> Result<i64, ApiError> {
    Ok(connection.query_row(
        "SELECT COUNT(*) FROM history_records
          WHERE thread_id=?1 AND kind='activity' AND json_valid(payload)
            AND json_extract(payload,'$.type')=?2
            AND json_extract(payload,'$.reason')='blocked'
            AND json_extract(payload,'$.input_record_id')=?3",
        params![thread_id, TYPE_CHILD_CONTINUE, input_record_id],
        |row| row.get(0),
    )?)
}

fn record_child_follow_up(
    connection: &Connection,
    thread_id: &str,
    payload: Value,
) -> Result<(), ApiError> {
    persist_history_record(
        connection,
        HistoryRecordInsert {
            thread_id,
            kind: "activity",
            payload: &payload,
            created_at: now(),
        },
    )?;
    Ok(())
}

fn format_child_detail_line(child: &DirectChildDetail) -> String {
    let state = if child.status == "running" {
        "running"
    } else if child.blocked && child.status != "failed" {
        "blocked"
    } else {
        child.status.as_str()
    };
    let mut line = format!(
        "- {} (`{}`) [status={state}, spent=${:.4}]",
        child.title, child.id, child.spent_usd
    );
    if child.status == "running" {
        if let Some(summary) = child.running_summary.as_deref()
            && !summary.trim().is_empty()
        {
            line.push_str(&format!("\n  Progress: {}", truncate_text(summary, 240)));
        }
        return line;
    }
    if !child.answer.is_empty() {
        line.push_str(&format!("\n  Message: {}", child.answer));
    } else if let Some(reason) = child.empty_reason.as_deref() {
        line.push_str(&format!("\n  Reason: {reason}"));
    }
    line
}

fn blocked_children_nudge(
    nudge: i64,
    blocked_children: &[DirectChildDetail],
    running_children: &[DirectChildDetail],
) -> String {
    let count = blocked_children.len();
    let noun = if count == 1 {
        "child Thread is"
    } else {
        "child Threads are"
    };
    let mut lines = String::new();
    for child in blocked_children {
        lines.push_str(&format_child_detail_line(child));
        lines.push('\n');
    }
    let running_section = if running_children.is_empty() {
        String::new()
    } else {
        let mut section = format!("\nStill running ({}):\n", running_children.len());
        for child in running_children {
            section.push_str(&format_child_detail_line(child));
            section.push('\n');
        }
        section
    };
    let header = if nudge >= MAX_BLOCKED_FOLLOW_UPS {
        format!(
            "[Runtime child follow-up {nudge} of {MAX_BLOCKED_FOLLOW_UPS}, the last one — not the user; the user has not replied]"
        )
    } else {
        format!(
            "[Runtime child follow-up {nudge} of {MAX_BLOCKED_FOLLOW_UPS} — not the user; the user has not replied]"
        )
    };
    let warning = if nudge >= MAX_BLOCKED_FOLLOW_UPS {
        "\nThis is the final automatic reminder: if any child remains blocked after this turn and you do not call block_thread yourself, the runtime will automatically block this Thread so it escalates instead of finishing."
    } else if nudge * 2 > MAX_BLOCKED_FOLLOW_UPS {
        "\nMore than half of the follow-up reminders are used: resolve the blocked child now with control_thread, or call block_thread to escalate."
    } else {
        ""
    };
    format!(
        "{header}\n\
         {count} direct {noun} blocked and waiting on you, so this Thread cannot finish yet:\n\
         {lines}{running_section}\
         Handle each blocked child now:\n\
         - If you can resolve it yourself, call control_thread (`message` to answer/guide it, `top_up` + `continue` if it hit its budget slice, or `stop` if it is no longer needed).\n\
         - If you cannot resolve it yourself (it needs a decision, credential, or higher budget from your parent/user), call block_thread once and explain in your reply what is needed.{warning}"
    )
}

fn settled_children_nudge(
    newly_settled: &[DirectChildDetail],
    other_blocked: &[DirectChildDetail],
    running_children: &[DirectChildDetail],
) -> String {
    let mut body = String::from(
        "[Runtime child follow-up — not the user; the user has not replied]\n\
         The runtime waited for your running child Thread(s) so this Thread would not finish early.\n",
    );
    if !newly_settled.is_empty() {
        body.push_str("\nNewly settled direct child Thread(s):\n");
        for child in newly_settled {
            body.push_str(&format_child_detail_line(child));
            body.push('\n');
        }
    }
    if !other_blocked.is_empty() {
        body.push_str("\nOther blocked direct child Thread(s) still waiting on you:\n");
        for child in other_blocked {
            body.push_str(&format_child_detail_line(child));
            body.push('\n');
        }
    }
    if !running_children.is_empty() {
        body.push_str(&format!(
            "\nDirect child Thread(s) still running ({}):\n",
            running_children.len()
        ));
        for child in running_children {
            body.push_str(&format_child_detail_line(child));
            body.push('\n');
        }
    }
    let has_blocked = newly_settled
        .iter()
        .any(|child| child.blocked && child.status != "failed")
        || !other_blocked.is_empty();
    if has_blocked {
        body.push_str(
            "\nAt least one child Thread is blocked: handle it with control_thread (`message`, `top_up`/`continue`, or `stop`), or call block_thread and explain what your parent/user must provide if you cannot resolve it yourself.",
        );
    } else if !running_children.is_empty() {
        body.push_str(
            "\nProcess the settled result(s) and continue following up on the running child Thread(s) (use wait_for_thread or control_thread as needed). This Thread will keep following up until all child Threads finish.",
        );
    } else {
        body.push_str(
            "\nAll direct child Threads have finished. Synthesize their results and deliver your final response.",
        );
    }
    body
}

fn auto_block_for_children(
    connection: &mut Connection,
    thread_id: &str,
    blocked_children: &[DirectChildDetail],
) -> Result<String, ApiError> {
    let summary = blocked_children
        .iter()
        .map(|child| format!("「{}」({})", child.title, child.id))
        .collect::<Vec<_>>()
        .join("、");
    let content = format!(
        "Blocked automatically: direct child Thread(s) {summary} remain blocked and were not resolved by this Thread. Resolve the child Thread(s) or reply here with instructions to continue."
    );
    let ids: Vec<&str> = blocked_children.iter().map(|c| c.id.as_str()).collect();
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let changed = transaction.execute(
        "UPDATE threads SET blocked=1, unread=CASE WHEN parent_thread_id IS NULL AND archived_at IS NULL THEN 1 ELSE unread END WHERE id=? AND blocked=0",
        [thread_id],
    )?;
    if changed != 0 {
        persist_history_record(
            &transaction,
            HistoryRecordInsert {
                thread_id,
                kind: "activity",
                payload: &json!({
                    "role": "system",
                    "content": content,
                    "blocked_child_ids": ids,
                }),
                created_at: now(),
            },
        )?;
    }
    transaction.commit()?;
    Ok(content)
}

/// Synchronous decision step for already-blocked direct children.
/// Returns `Ok(None)` when there are no settled blocked direct children (so the
/// caller may either wait on running children or finish).
pub(super) fn decide_blocked_children_in(
    connection: &mut Connection,
    thread_id: &str,
    input_record_id: i64,
) -> Result<Option<ChildFollowUp>, ApiError> {
    let (_, is_blocked, _) = state_of(connection, thread_id)?;
    if is_blocked || is_voice_master_thread(connection, thread_id)? {
        return Ok(Some(ChildFollowUp::Done));
    }
    let children = direct_children(connection, thread_id)?;
    let blocked_rows: Vec<&DirectChildRow> = children
        .iter()
        .filter(|child| child.status != "running" && child.blocked && child.status != "failed")
        .collect();
    if blocked_rows.is_empty() {
        return Ok(None);
    }
    let blocked_details = blocked_rows
        .iter()
        .map(|row| child_detail(connection, row))
        .collect::<Result<Vec<_>, _>>()?;
    let used = blocked_follow_ups(connection, thread_id, input_record_id)?;
    if used >= MAX_BLOCKED_FOLLOW_UPS {
        let content = auto_block_for_children(connection, thread_id, &blocked_details)?;
        return Ok(Some(ChildFollowUp::AutoBlocked(content)));
    }
    let running_details = children
        .iter()
        .filter(|child| child.status == "running")
        .map(|row| child_detail(connection, row))
        .collect::<Result<Vec<_>, _>>()?;
    let nudge = used + 1;
    record_child_follow_up(
        connection,
        thread_id,
        json!({
            "type": TYPE_CHILD_CONTINUE,
            "reason": "blocked",
            "input_record_id": input_record_id,
            "nudge": nudge,
            "blocked": blocked_details.len(),
            "running": running_details.len(),
        }),
    )?;
    connection.execute(
        "UPDATE threads SET status='running' WHERE id=?",
        [thread_id],
    )?;
    Ok(Some(ChildFollowUp::Continue(blocked_children_nudge(
        nudge,
        &blocked_details,
        &running_details,
    ))))
}

/// Prevents a parent Thread from finishing while any direct child is still
/// `running` or `blocked`.
///
/// - If any direct child is already settled and `blocked`, hands the turn back
///   to the parent immediately with the child's status and message so the parent
///   can resolve it via `control_thread` or escalate via `block_thread`.
/// - Otherwise, if any direct child is still `running`, waits silently in the
///   kernel (consuming zero tokens) until at least one watched child settles or
///   blocks, then hands the turn back with the settled result(s) and remaining
///   child status so the parent keeps following up automatically.
pub(super) async fn follow_up_children(
    state: &AppState,
    user: &User,
    thread_id: &str,
    input_record_id: i64,
    cancellation: &mut watch::Receiver<bool>,
) -> Result<ChildFollowUp, ApiError> {
    if *cancellation.borrow() {
        return Err(ApiError::cancelled());
    }
    // Step 1: check exemption, parent block, and already-settled blocked children.
    let tid = thread_id.to_owned();
    if let Some(decision) = user_db(state, user, true, move |connection| {
        decide_blocked_children_in(connection, &tid, input_record_id)
    })
    .await?
    {
        if matches!(decision, ChildFollowUp::AutoBlocked(_)) {
            state.notify_thread_settled(user, thread_id);
        }
        return Ok(decision);
    }

    // Step 2: check running direct children. Subscribe before probing so no
    // child settlement event can be missed between probe and wait.
    let mut events = state.thread_events.subscribe();
    let tid = thread_id.to_owned();
    let watched: HashSet<String> = user_db(state, user, true, move |connection| {
        let (_, is_blocked, _) = state_of(connection, &tid)?;
        if is_blocked || is_voice_master_thread(connection, &tid)? {
            return Ok(HashSet::new());
        }
        let running: HashSet<String> = direct_children(connection, &tid)?
            .into_iter()
            .filter(|child| child.status == "running")
            .map(|child| child.id)
            .collect();
        if !running.is_empty() {
            connection.execute("UPDATE threads SET status='running' WHERE id=?", [&tid])?;
        }
        Ok(running)
    })
    .await?;

    if watched.is_empty() {
        return Ok(ChildFollowUp::Done);
    }

    state
        .set_phase(user, thread_id, input_record_id, Phase::Kernel)
        .await;
    let mut fallback = tokio::time::interval(WAIT_FALLBACK_TICK);
    fallback.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    fallback.tick().await;
    let mut watch_cancel = true;
    let mut events_open = true;

    loop {
        if *cancellation.borrow() {
            return Err(ApiError::cancelled());
        }
        let tid = thread_id.to_owned();
        let watched_probe = watched.clone();
        let ready = user_db(state, user, true, move |connection| {
            let (parent_status, parent_blocked, _) = state_of(connection, &tid)?;
            if parent_blocked || parent_status != "running" {
                return Ok(Some(ChildFollowUp::Done));
            }
            let children = direct_children(connection, &tid)?;
            let newly_settled_rows: Vec<&DirectChildRow> = children
                .iter()
                .filter(|child| watched_probe.contains(&child.id) && child.status != "running")
                .collect();
            let other_blocked_rows: Vec<&DirectChildRow> = children
                .iter()
                .filter(|child| {
                    !watched_probe.contains(&child.id)
                        && child.status != "running"
                        && child.blocked
                        && child.status != "failed"
                })
                .collect();
            let running_rows: Vec<&DirectChildRow> = children
                .iter()
                .filter(|child| child.status == "running")
                .collect();
            if newly_settled_rows.is_empty()
                && other_blocked_rows.is_empty()
                && !running_rows.is_empty()
            {
                return Ok(None);
            }
            let newly_settled = newly_settled_rows
                .iter()
                .map(|row| child_detail(connection, row))
                .collect::<Result<Vec<_>, _>>()?;
            let other_blocked = other_blocked_rows
                .iter()
                .map(|row| child_detail(connection, row))
                .collect::<Result<Vec<_>, _>>()?;
            let running_details = running_rows
                .iter()
                .map(|row| child_detail(connection, row))
                .collect::<Result<Vec<_>, _>>()?;
            let total_blocked = newly_settled
                .iter()
                .filter(|child| child.blocked && child.status != "failed")
                .count()
                + other_blocked.len();
            record_child_follow_up(
                connection,
                &tid,
                json!({
                    "type": TYPE_CHILD_CONTINUE,
                    "reason": "settled",
                    "input_record_id": input_record_id,
                    "settled": newly_settled.len(),
                    "blocked": total_blocked,
                    "running": running_details.len(),
                }),
            )?;
            connection.execute("UPDATE threads SET status='running' WHERE id=?", [&tid])?;
            Ok(Some(ChildFollowUp::Continue(settled_children_nudge(
                &newly_settled,
                &other_blocked,
                &running_details,
            ))))
        })
        .await?;

        if let Some(outcome) = ready {
            return Ok(outcome);
        }

        loop {
            tokio::select! {
                changed = cancellation.changed(), if watch_cancel => match changed {
                    Ok(()) if *cancellation.borrow() => return Err(ApiError::cancelled()),
                    Ok(()) => {}
                    Err(_) => watch_cancel = false,
                },
                _ = fallback.tick() => break,
                recv = events.recv(), if events_open => match recv {
                    Ok((uid, _)) if uid == user.id => break,
                    Ok(_) => {}
                    Err(tokio::sync::broadcast::error::RecvError::Lagged(_)) => break,
                    Err(tokio::sync::broadcast::error::RecvError::Closed) => events_open = false,
                },
            }
        }
    }
}
