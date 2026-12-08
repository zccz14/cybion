import type { ThreadDisplayStatus } from "@zccz14/cybion-components/internal"

/** Maximum number of child rows shown while the branch list is collapsed. */
export const COLLAPSED_BRANCH_LIMIT = 3

export type BranchNodeStatusLike = {
  status: "idle" | "running" | "failed"
  display_status: ThreadDisplayStatus
  blocked: boolean
}

export function isRunningBranchNode(node: BranchNodeStatusLike): boolean {
  return node.status === "running" || node.display_status === "running" || node.display_status === "compacting"
}

export function isBlockedBranchNode(node: BranchNodeStatusLike): boolean {
  if (isRunningBranchNode(node)) return false
  return node.display_status === "blocked" || (node.blocked && node.status !== "failed")
}

function branchNodePriority(node: BranchNodeStatusLike): number {
  if (isRunningBranchNode(node)) return 0
  if (isBlockedBranchNode(node)) return 1
  return 2
}

/** Running children come first, then blocked children, then settled rows; ties
 * keep the server's depth / recency ordering. */
export function sortBranchNodes<T extends BranchNodeStatusLike>(nodes: readonly T[]): T[] {
  return [...nodes].sort((left, right) => branchNodePriority(left) - branchNodePriority(right))
}

export function countBranchAttention(nodes: readonly BranchNodeStatusLike[]): { running: number; blocked: number } {
  let running = 0
  let blocked = 0
  for (const node of nodes) {
    if (isRunningBranchNode(node)) running += 1
    else if (isBlockedBranchNode(node)) blocked += 1
  }
  return { running, blocked }
}

export function visibleBranchNodes<T>(
  nodes: readonly T[],
  expanded: boolean,
  limit: number = COLLAPSED_BRANCH_LIMIT,
): { nodes: readonly T[]; hiddenCount: number; collapsible: boolean } {
  const collapsible = nodes.length > limit
  if (!collapsible || expanded) {
    return { nodes, hiddenCount: 0, collapsible }
  }
  return {
    nodes: nodes.slice(0, limit),
    hiddenCount: nodes.length - limit,
    collapsible: true,
  }
}
