import assert from "node:assert/strict"
import test from "node:test"
import { COLLAPSED_BRANCH_LIMIT, countBranchAttention, sortBranchNodes, visibleBranchNodes, type BranchNodeStatusLike } from "../src/lib/thread-branch.ts"

type Node = BranchNodeStatusLike & { id: string }

function node(id: string, status: Node["status"], display_status: Node["display_status"], blocked = false): Node {
  return { id, status, display_status, blocked }
}

test("running and compacting children sort first, then blocked, then settled in stable order", () => {
  const input: Node[] = [
    node("completed-1", "idle", "completed"),
    node("failed-blocked", "failed", "failed", true),
    node("blocked-1", "idle", "blocked", true),
    node("running-1", "running", "running"),
    node("stopped-1", "idle", "stopped"),
    node("compacting-1", "running", "compacting"),
    node("blocked-2", "idle", "blocked", true),
    node("ready-1", "idle", "ready"),
  ]
  const sorted = sortBranchNodes(input)
  assert.deepEqual(
    sorted.map((item) => item.id),
    ["running-1", "compacting-1", "blocked-1", "blocked-2", "completed-1", "failed-blocked", "stopped-1", "ready-1"],
  )
  // Does not mutate the caller's array.
  assert.equal(input[0].id, "completed-1")
})

test("attention counts active running/compacting and blocked rows separately", () => {
  const nodes: Node[] = [
    node("r1", "running", "running"),
    node("r2", "running", "compacting"),
    node("b1", "idle", "blocked", true),
    node("fb", "failed", "failed", true),
    node("c1", "idle", "completed"),
  ]
  assert.deepEqual(countBranchAttention(nodes), { running: 2, blocked: 1 })
})

test("long branch lists collapse to the default limit and expand to every node", () => {
  const short = [1, 2, 3]
  assert.deepEqual(visibleBranchNodes(short, false), {
    nodes: [1, 2, 3],
    hiddenCount: 0,
    collapsible: false,
  })

  const long = Array.from({ length: 15 }, (_, index) => index + 1)
  const collapsed = visibleBranchNodes(long, false)
  assert.equal(collapsed.collapsible, true)
  assert.equal(collapsed.nodes.length, COLLAPSED_BRANCH_LIMIT)
  assert.equal(collapsed.hiddenCount, 15 - COLLAPSED_BRANCH_LIMIT)
  assert.deepEqual(collapsed.nodes, [1, 2, 3])

  const expanded = visibleBranchNodes(long, true)
  assert.equal(expanded.collapsible, true)
  assert.equal(expanded.hiddenCount, 0)
  assert.equal(expanded.nodes.length, 15)
})
