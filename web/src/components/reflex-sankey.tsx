type Language = "en" | "zh"

export type BayesianSankeyFlow = {
  total_triggered: number
  dropped_stale: number
  delivered_t: number
  withheld_c: number
  withheld_root_control: number
  withheld_bayesian: number
  t_pending_cooldown: number
  t_unobservable: number
  t_resolved: number
  t_stuck: number
  t_derailed: number
  c_pending_cooldown: number
  c_unobservable: number
  c_resolved: number
  c_stuck: number
  c_derailed: number
  bayesian_updated_t: number
  bayesian_updated_c: number
}

type NodeSpec = {
  id: string
  col: number
  label: string
  sublabel?: string
  value: number
  fill: string
  stroke: string
}

type LinkSpec = {
  from: string
  to: string
  value: number
  color: string
  label: string
}

type NodeBox = NodeSpec & {
  x: number
  y: number
  w: number
  h: number
  outOffset: number
  inOffset: number
}

const LABELS = {
  en: {
    ariaLabel: "Reflex Bayesian evaluation Sankey flow",
    empty: "No Reflex triggers in this window yet. Once rules fire, exposures flow through delivery/withholding, 24h cooldown, blinded evaluation, and two-arm Bayesian posterior updates here.",
    colTrigger: "Triggers",
    colDispatch: "Dispatch",
    colEval: "24h Cooldown & Blind Eval",
    colBayes: "Bayesian Update",
    nTriggered: "Rule triggers",
    nStale: "Dropped stale",
    nDelivered: "Delivered (T)",
    nWithheld: "Withheld (C)",
    nCooldown: "Cooldown pending",
    nUnobs: "Unobservable",
    nResolved: "Resolved",
    nStuck: "Stuck",
    nDerailed: "Derailed",
    nBayes: "Two-arm posterior",
    withheldSub: "H2 {root} · Bayes {bayes}",
    bayesSub: "T {t} · C {c}",
  },
  zh: {
    ariaLabel: "条件反射贝叶斯评估流向桑基图",
    empty: "当前时间窗口内尚无条件反射触发。规则命中后，样本流向（送达/留空 → 24h 冷却盲评 → 双臂贝叶斯更新）将实时呈现于此。",
    colTrigger: "规则触发",
    colDispatch: "投递分流",
    colEval: "24h 冷却与匿名盲评",
    colBayes: "贝叶斯更新",
    nTriggered: "规则触发",
    nStale: "过时丢弃",
    nDelivered: "实际送达 T",
    nWithheld: "留空对照 C",
    nCooldown: "冷却待评",
    nUnobs: "不可观测",
    nResolved: "真正破局 Resolved",
    nStuck: "未解决 Stuck",
    nDerailed: "跑偏恶化 Derailed",
    nBayes: "双臂贝叶斯更新",
    withheldSub: "外层对照 {root} · 内层留空 {bayes}",
    bayesSub: "T 臂 {t} · C 臂 {c}",
  },
} as const

const VIEW_W = 940
const VIEW_H = 340
const TOP_PAD = 34
const BOTTOM_PAD = 18
const COL_X = [16, 232, 476, 742] as const
const COL_W = [140, 152, 168, 182] as const
const NODE_GAP = 12
const MIN_NODE_H = 26

function layoutColumn(nodes: NodeSpec[], colIdx: number): NodeBox[] {
  const active = nodes.filter((n) => n.value > 0)
  const list = active.length > 0 ? active : nodes.slice(0, 1)
  const usableH = VIEW_H - TOP_PAD - BOTTOM_PAD
  const gapTotal = Math.max(0, list.length - 1) * NODE_GAP
  const availH = Math.max(40, usableH - gapTotal)
  const sum = list.reduce((acc, n) => acc + Math.max(0, n.value), 0)

  const rawHeights = list.map((n) => {
    if (sum <= 0) return Math.max(MIN_NODE_H, availH / list.length)
    return Math.max(MIN_NODE_H, (n.value / sum) * availH)
  })
  const heightSum = rawHeights.reduce((a, b) => a + b, 0)
  const scale = heightSum > availH ? availH / heightSum : 1
  const heights = rawHeights.map((h) => Math.max(18, h * scale))
  const totalBlockH = heights.reduce((a, b) => a + b, 0) + gapTotal
  let cursorY = TOP_PAD + Math.max(0, (usableH - totalBlockH) / 2)

  return list.map((node, idx) => {
    const h = heights[idx]
    const box: NodeBox = {
      ...node,
      x: COL_X[colIdx],
      y: cursorY,
      w: COL_W[colIdx],
      h,
      outOffset: 0,
      inOffset: 0,
    }
    cursorY += h + NODE_GAP
    return box
  })
}

function ribbonPath(
  x0: number,
  y0Top: number,
  y0Bot: number,
  x1: number,
  y1Top: number,
  y1Bot: number,
): string {
  const mx = (x0 + x1) / 2
  return [
    `M ${x0.toFixed(1)} ${y0Top.toFixed(1)}`,
    `C ${mx.toFixed(1)} ${y0Top.toFixed(1)}, ${mx.toFixed(1)} ${y1Top.toFixed(1)}, ${x1.toFixed(1)} ${y1Top.toFixed(1)}`,
    `L ${x1.toFixed(1)} ${y1Bot.toFixed(1)}`,
    `C ${mx.toFixed(1)} ${y1Bot.toFixed(1)}, ${mx.toFixed(1)} ${y0Bot.toFixed(1)}, ${x0.toFixed(1)} ${y0Bot.toFixed(1)}`,
    "Z",
  ].join(" ")
}

export function ReflexSankey({
  language,
  flow,
}: {
  language: Language
  flow: BayesianSankeyFlow
}) {
  const t = LABELS[language]
  if (flow.total_triggered <= 0) {
    return (
      <div className="rounded-md border border-dashed px-4 py-6 text-center text-xs text-muted-foreground">
        {t.empty}
      </div>
    )
  }

  const pendingTotal = flow.t_pending_cooldown + flow.c_pending_cooldown
  const unobsTotal = flow.t_unobservable + flow.c_unobservable
  const resolvedTotal = flow.t_resolved + flow.c_resolved
  const stuckTotal = flow.t_stuck + flow.c_stuck
  const derailedTotal = flow.t_derailed + flow.c_derailed
  const bayesianTotal = flow.bayesian_updated_t + flow.bayesian_updated_c

  const col0: NodeSpec[] = [
    {
      id: "triggered",
      col: 0,
      label: t.nTriggered,
      value: flow.total_triggered,
      fill: "rgba(113, 113, 122, 0.10)",
      stroke: "rgba(113, 113, 122, 0.42)",
    },
  ]

  const col1: NodeSpec[] = [
    {
      id: "stale",
      col: 1,
      label: t.nStale,
      value: flow.dropped_stale,
      fill: "rgba(113, 113, 122, 0.09)",
      stroke: "rgba(113, 113, 122, 0.35)",
    },
    {
      id: "delivered",
      col: 1,
      label: t.nDelivered,
      value: flow.delivered_t,
      fill: "rgba(16, 185, 129, 0.14)",
      stroke: "rgba(16, 185, 129, 0.55)",
    },
    {
      id: "withheld",
      col: 1,
      label: t.nWithheld,
      sublabel: t.withheldSub
        .replace("{root}", String(flow.withheld_root_control))
        .replace("{bayes}", String(flow.withheld_bayesian)),
      value: flow.withheld_c,
      fill: "rgba(100, 116, 139, 0.14)",
      stroke: "rgba(100, 116, 139, 0.55)",
    },
  ]

  const col2: NodeSpec[] = [
    {
      id: "cooldown",
      col: 2,
      label: t.nCooldown,
      value: pendingTotal,
      fill: "rgba(245, 158, 11, 0.14)",
      stroke: "rgba(245, 158, 11, 0.55)",
    },
    {
      id: "unobservable",
      col: 2,
      label: t.nUnobs,
      value: unobsTotal,
      fill: "rgba(113, 113, 122, 0.09)",
      stroke: "rgba(113, 113, 122, 0.35)",
    },
    {
      id: "resolved",
      col: 2,
      label: t.nResolved,
      value: resolvedTotal,
      fill: "rgba(16, 185, 129, 0.16)",
      stroke: "rgba(16, 185, 129, 0.65)",
    },
    {
      id: "stuck",
      col: 2,
      label: t.nStuck,
      value: stuckTotal,
      fill: "rgba(245, 158, 11, 0.16)",
      stroke: "rgba(245, 158, 11, 0.60)",
    },
    {
      id: "derailed",
      col: 2,
      label: t.nDerailed,
      value: derailedTotal,
      fill: "rgba(239, 68, 68, 0.16)",
      stroke: "rgba(239, 68, 68, 0.65)",
    },
  ]

  const col3: NodeSpec[] = [
    {
      id: "bayesian",
      col: 3,
      label: t.nBayes,
      sublabel: t.bayesSub
        .replace("{t}", String(flow.bayesian_updated_t))
        .replace("{c}", String(flow.bayesian_updated_c)),
      value: bayesianTotal,
      fill: "rgba(59, 130, 246, 0.11)",
      stroke: "rgba(59, 130, 246, 0.45)",
    },
  ]

  const boxes = [
    ...layoutColumn(col0, 0),
    ...layoutColumn(col1, 1),
    ...layoutColumn(col2, 2),
    ...(bayesianTotal > 0 ? layoutColumn(col3, 3) : []),
  ]
  const boxMap = new Map(boxes.map((b) => [b.id, b]))

  const links: LinkSpec[] = [
    { from: "triggered", to: "stale", value: flow.dropped_stale, color: "rgba(148, 163, 184, 0.30)", label: `${t.nTriggered} → ${t.nStale}: ${flow.dropped_stale}` },
    { from: "triggered", to: "delivered", value: flow.delivered_t, color: "rgba(16, 185, 129, 0.28)", label: `${t.nTriggered} → ${t.nDelivered}: ${flow.delivered_t}` },
    { from: "triggered", to: "withheld", value: flow.withheld_c, color: "rgba(100, 116, 139, 0.28)", label: `${t.nTriggered} → ${t.nWithheld}: ${flow.withheld_c}` },

    { from: "delivered", to: "cooldown", value: flow.t_pending_cooldown, color: "rgba(245, 158, 11, 0.25)", label: `${t.nDelivered} → ${t.nCooldown}: ${flow.t_pending_cooldown}` },
    { from: "delivered", to: "unobservable", value: flow.t_unobservable, color: "rgba(148, 163, 184, 0.25)", label: `${t.nDelivered} → ${t.nUnobs}: ${flow.t_unobservable}` },
    { from: "delivered", to: "resolved", value: flow.t_resolved, color: "rgba(16, 185, 129, 0.32)", label: `${t.nDelivered} → ${t.nResolved}: ${flow.t_resolved}` },
    { from: "delivered", to: "stuck", value: flow.t_stuck, color: "rgba(245, 158, 11, 0.28)", label: `${t.nDelivered} → ${t.nStuck}: ${flow.t_stuck}` },
    { from: "delivered", to: "derailed", value: flow.t_derailed, color: "rgba(239, 68, 68, 0.34)", label: `${t.nDelivered} → ${t.nDerailed}: ${flow.t_derailed}` },

    { from: "withheld", to: "cooldown", value: flow.c_pending_cooldown, color: "rgba(245, 158, 11, 0.20)", label: `${t.nWithheld} → ${t.nCooldown}: ${flow.c_pending_cooldown}` },
    { from: "withheld", to: "unobservable", value: flow.c_unobservable, color: "rgba(148, 163, 184, 0.20)", label: `${t.nWithheld} → ${t.nUnobs}: ${flow.c_unobservable}` },
    { from: "withheld", to: "resolved", value: flow.c_resolved, color: "rgba(16, 185, 129, 0.22)", label: `${t.nWithheld} → ${t.nResolved}: ${flow.c_resolved}` },
    { from: "withheld", to: "stuck", value: flow.c_stuck, color: "rgba(245, 158, 11, 0.22)", label: `${t.nWithheld} → ${t.nStuck}: ${flow.c_stuck}` },
    { from: "withheld", to: "derailed", value: flow.c_derailed, color: "rgba(239, 68, 68, 0.24)", label: `${t.nWithheld} → ${t.nDerailed}: ${flow.c_derailed}` },

    { from: "resolved", to: "bayesian", value: resolvedTotal, color: "rgba(16, 185, 129, 0.32)", label: `${t.nResolved} → ${t.nBayes}: ${resolvedTotal}` },
    { from: "stuck", to: "bayesian", value: stuckTotal, color: "rgba(245, 158, 11, 0.28)", label: `${t.nStuck} → ${t.nBayes}: ${stuckTotal}` },
    { from: "derailed", to: "bayesian", value: derailedTotal, color: "rgba(239, 68, 68, 0.34)", label: `${t.nDerailed} → ${t.nBayes}: ${derailedTotal}` },
  ].filter((link) => link.value > 0 && boxMap.has(link.from) && boxMap.has(link.to))

  const ribbons = links.map((link) => {
    const src = boxMap.get(link.from)!
    const dst = boxMap.get(link.to)!
    const srcH = src.value > 0 ? (link.value / src.value) * src.h : 0
    const dstH = dst.value > 0 ? (link.value / dst.value) * dst.h : 0
    const y0Top = src.y + src.outOffset
    const y0Bot = y0Top + Math.max(2, srcH)
    const y1Top = dst.y + dst.inOffset
    const y1Bot = y1Top + Math.max(2, dstH)
    src.outOffset += srcH
    dst.inOffset += dstH
    return {
      key: `${link.from}-${link.to}`,
      d: ribbonPath(src.x + src.w, y0Top, Math.min(src.y + src.h, y0Bot), dst.x, y1Top, Math.min(dst.y + dst.h, y1Bot)),
      color: link.color,
      label: link.label,
    }
  })

  const colHeaders = [t.colTrigger, t.colDispatch, t.colEval, t.colBayes]

  return (
    <div className="w-full overflow-x-auto">
      <svg
        viewBox={`0 0 ${VIEW_W} ${VIEW_H}`}
        role="img"
        aria-label={t.ariaLabel}
        className="h-auto w-full min-w-[680px] select-none"
      >
        {colHeaders.map((heading, idx) => (
          <text
            key={heading}
            x={COL_X[idx] + COL_W[idx] / 2}
            y={18}
            textAnchor="middle"
            className="fill-muted-foreground text-[11px] font-medium"
          >
            {heading}
          </text>
        ))}

        {ribbons.map((ribbon) => (
          <path key={ribbon.key} d={ribbon.d} fill={ribbon.color}>
            <title>{ribbon.label}</title>
          </path>
        ))}

        {boxes.map((box) => (
          <g key={box.id}>
            <rect
              x={box.x}
              y={box.y}
              width={box.w}
              height={box.h}
              rx={6}
              fill={box.fill}
              stroke={box.stroke}
              strokeWidth={1.2}
            >
              <title>{`${box.label}: ${box.value}`}</title>
            </rect>
            <text
              x={box.x + 9}
              y={box.y + (box.sublabel && box.h >= 38 ? box.h / 2 - 4 : box.h / 2 + 4)}
              className="fill-foreground text-[11px] font-medium"
            >
              {box.label}
            </text>
            <text
              x={box.x + box.w - 9}
              y={box.y + (box.sublabel && box.h >= 38 ? box.h / 2 - 4 : box.h / 2 + 4)}
              textAnchor="end"
              className="fill-foreground font-mono text-[11px] font-semibold"
            >
              {box.value}
            </text>
            {box.sublabel && box.h >= 38 && (
              <text
                x={box.x + 9}
                y={box.y + box.h / 2 + 11}
                className="fill-muted-foreground font-mono text-[10px]"
              >
                {box.sublabel}
              </text>
            )}
          </g>
        ))}
      </svg>
    </div>
  )
}
