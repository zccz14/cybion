import assert from "node:assert/strict"
import test from "node:test"
import { createElement } from "react"
import { renderToStaticMarkup } from "react-dom/server"
import { MemoryRouter } from "react-router-dom"
import { QueryClient, QueryClientProvider } from "@tanstack/react-query"
import { createTestServer } from "./vite-server.ts"

test("reflex audit renders H2 ITT comparison, 6-way receipts, Fisher p (<0.001), distinct roots, and dual jump links", async () => {
  const server = await createTestServer({ server: { middlewareMode: true }, appType: "custom" })
  const client = new QueryClient({ defaultOptions: { queries: { staleTime: Infinity, retry: false } } })
  try {
    const { ReflexAudit } = await server.ssrLoadModule("/src/components/reflex-audit.tsx")
    client.setQueryData(["reflex-audit", "sess-1", "30d"], {
      enabled: true,
      shadow_rate: 0.2,
      window: "30d",
      generated_at: 1789373448,
      pack_id: "cybion-builtin-reflexes-v1",
      pack_hash: "abc",
      pack_source: "evolved",
      rules: [
        {
          id: "learned-pnpm-path",
          description: "Prepend homebrew bin for pnpm",
          prompt: "Prepend /opt/homebrew/bin before running pnpm.",
          max_lag: 4,
          refractory_events: 8,
          max_fires_per_session: 1,
          origin: "learned",
          stage: "candidate",
          shadow_rate: 0.5,
        },
      ],
      rule_clusters: {
        "learned-pnpm-path": { distinct_treatment_roots: 31, distinct_shadow_roots: 30 },
      },
      audit: {
        pack_id: "cybion-builtin-reflexes-v1",
        pack_hash: "abc",
        tapes_analyzed: 42,
        duplicate_tapes_skipped: 2,
        mismatched_pack_tapes_skipped: 0,
        unknown_rule_feedback_skipped: 1,
        invalid_feedback_skipped: 0,
        total_delivered: 36,
        total_shadow_withheld: 34,
        total_dropped_stale: 3,
        valid_treatment_n: 34,
        valid_shadow_n: 32,
        truncated_n: 4,
        treatment_repeat_rate: 0.2,
        shadow_repeat_rate: 0.5,
        delayed_relapse_rate: 0.088,
        repeat_rate_reduction: 0.3,
        stratified_repeat_reduction: 0.285,
        estimated_prevented_repeats: 9.7,
        receipts: {
          break_out: 21,
          ignored: 6,
          backfire: 1,
          delayed_relapse: 3,
          truncated: 4,
          inconclusive: 1,
        },
        rules: [
          {
            rule_id: "learned-pnpm-path",
            delivered_n: 36,
            shadow_n: 34,
            dropped_stale_n: 3,
            valid_treatment_n: 34,
            valid_shadow_n: 32,
            truncated_n: 4,
            treatment_repeat_rate: 0.2,
            shadow_repeat_rate: 0.5,
            delayed_relapse_rate: 0.088,
            causal_lift: 0.3,
            z_score: 2.55,
            fisher_p_value: 0.0002,
            estimated_prevented_repeats: 9.7,
            receipts: {
              break_out: 21,
              ignored: 6,
              backfire: 1,
              delayed_relapse: 3,
              truncated: 4,
              inconclusive: 1,
            },
            verdict: "keep_proven",
          },
        ],
      },
      h2: {
        min_settled_per_arm: 30,
        status: "collecting",
        total_eligible_root_tasks_in_window: 520,
        truncated: true,
        treatment: {
          root_tasks: 24,
          settled_root_tasks: 22,
          exposed_root_tasks: 9,
          delivered_root_tasks: 8,
          settled_idle_n: 18,
          blocked_n: 2,
          stopped_n: 1,
          failed_n: 1,
          running_n: 2,
          settled_idle_rate: 18 / 22,
          blocked_rate: 2 / 22,
          stopped_rate: 1 / 22,
          failed_rate: 1 / 22,
          cost_complete_settled_root_tasks: 22,
          cost_incomplete_settled_root_tasks: 0,
          known_total_cost_usd: 2.42,
          mean_cost_usd: 0.11,
          median_cost_usd: 0.095,
          p90_cost_usd: 0.24,
          cost_coverage_rate: 1.0,
          mean_requests: 5.2,
          mean_inference_secs: 42.5,
          mean_subthreads: 0.45,
          mean_worker_calls: 3.1,
          worker_call_failure_rate: 0.12,
          total_tokens: 180000,
          mean_tokens: 8000,
          cache_hit_rate: 0.78,
          delivered_hints: 12,
          shadow_withheld_hints: 0,
          dropped_stale_hints: 1,
        },
        shadow_control: {
          root_tasks: 8,
          settled_root_tasks: 7,
          exposed_root_tasks: 3,
          delivered_root_tasks: 0,
          settled_idle_n: 5,
          blocked_n: 1,
          stopped_n: 0,
          failed_n: 1,
          running_n: 1,
          settled_idle_rate: 5 / 7,
          blocked_rate: 1 / 7,
          stopped_rate: 0,
          failed_rate: 1 / 7,
          cost_complete_settled_root_tasks: 7,
          cost_incomplete_settled_root_tasks: 0,
          known_total_cost_usd: 1.12,
          mean_cost_usd: 0.14,
          median_cost_usd: 0.12,
          p90_cost_usd: 0.29,
          cost_coverage_rate: 1.0,
          mean_requests: 6.4,
          mean_inference_secs: 51.0,
          mean_subthreads: 0.5,
          mean_worker_calls: 4.0,
          worker_call_failure_rate: 0.2,
          total_tokens: 72000,
          mean_tokens: 9500,
          cache_hit_rate: 0.72,
          delivered_hints: 0,
          shadow_withheld_hints: 4,
          dropped_stale_hints: 0,
        },
        mean_cost_delta_usd: -0.03,
        mean_cost_delta_pct: -0.03 / 0.14,
        median_cost_delta_usd: -0.025,
        settled_idle_rate_delta: 18 / 22 - 5 / 7,
        mean_inference_secs_delta: -8.5,
        unassigned_root_tasks_in_window: 5,
        legacy_ineligible_root_tasks_in_window: 7,
        includes_offline_amortization: false,
      },
      recent_events: [
        {
          record_id: 908777,
          thread_id: "th-reflex-1",
          thread_title: "Deploy check",
          created_at: 1789373448,
          reflex_id: "learned-pnpm-path",
          hint_id: "h-99",
          status: "delivered",
          based_on_seq: 12,
          current_seq: 12,
        },
      ],
      evolution: {
        auto_train_enabled: true,
        last_run_at: 1789373400,
        last_consolidate_at: 1789373400,
        active_rules: 5,
        candidate_rules: 1,
        pruned_rules: 1,
        learned_rules: 1,
        uncovered_pain_points: [
          {
            cluster_id: "c_1234",
            tool: "bash",
            exit_code: 127,
            normalized_error: "zsh:#: command not found: pnpm",
            affected_tapes: 3,
            uncovered_repeats: 4,
          },
        ],
        recent_evolution: [
          {
            timestamp: 1789373400,
            kind: "learned_candidate",
            rule_id: "learned-pnpm-path",
            summary: "offline replay passed (hit=3/3, fp=0/4) -> candidate (target 50% shadow)",
          },
        ],
      },
    })
    for (const language of ["en", "zh"] as const) {
      const html = renderToStaticMarkup(createElement(QueryClientProvider, { client },
        createElement(MemoryRouter, { initialEntries: ["/reflex"] },
          createElement(ReflexAudit, { language, sessionId: "sess-1", request: () => { throw new Error("cached") } }),
        ),
      ))
      assert.match(html, /href="\/threads\/th-reflex-1\?record=908777"/)
      assert.match(html, /href="\/archive\?id=908777"/)
      assert.ok(html.includes("#908777"))
      assert.ok(html.includes("learned-pnpm-path"))
      assert.ok(html.includes("zsh:#: command not found: pnpm"))
      assert.ok(html.includes("shadow 50%"))
      assert.ok(html.includes("+28.5 pp"))
      assert.ok(html.includes("+9.7"))
      assert.ok(html.includes("&lt;0.001"))
      assert.ok(html.includes("34 / 32"))
      assert.ok(html.includes("31 / 30"))
      assert.ok(html.includes("24 / 22 / 9 / 8"))
      assert.ok(html.includes("-$0.0300 (-21.4%)"))
      assert.ok(html.includes(language === "en" ? "KEEP (EXPLORATORY)" : "探索性通过"))
      assert.ok(html.includes(language === "en" ? "Honest 6-way receipts" : "诚实六分类收据"))
      assert.ok(html.includes(language === "en" ? "H2 Root-Task End-to-End ITT Comparison" : "H2 根任务级端到端 ITT 对比"))
      assert.ok(html.includes(language === "en" ? "7 legacy root tasks with pre-existing execution history" : "7 个存在既有执行历史的旧根任务"))
      assert.ok(html.includes(language === "en" ? "32 of 520" : "32 / 520"))
      assert.ok(html.includes("target shadow 50%"))
    }
  } finally {
    client.clear()
    await server.close()
  }
})

test("reflex audit never substitutes crude repeat reduction when stratified_repeat_reduction is null", async () => {
  const server = await createTestServer({ server: { middlewareMode: true }, appType: "custom" })
  const client = new QueryClient({ defaultOptions: { queries: { staleTime: Infinity, retry: false } } })
  try {
    const { ReflexAudit } = await server.ssrLoadModule("/src/components/reflex-audit.tsx")
    client.setQueryData(["reflex-audit", "sess-null", "30d"], {
      enabled: true,
      shadow_rate: 0.2,
      window: "30d",
      generated_at: 1789373448,
      pack_id: "cybion-builtin-reflexes-v1",
      pack_hash: "abc",
      pack_source: "builtin",
      rules: [],
      audit: {
        pack_id: "cybion-builtin-reflexes-v1",
        pack_hash: "abc",
        tapes_analyzed: 2,
        total_delivered: 1,
        total_shadow_withheld: 1,
        total_dropped_stale: 0,
        treatment_repeat_rate: 0.0,
        shadow_repeat_rate: 1.0,
        repeat_rate_reduction: 1.0,
        stratified_repeat_reduction: null,
        estimated_prevented_repeats: 0,
        receipts: { break_out: 1, ignored: 0, backfire: 0, inconclusive: 0, delayed_relapse: 0, truncated: 0 },
        rules: [],
      },
      recent_events: [],
    })
    for (const language of ["en", "zh"] as const) {
      const html = renderToStaticMarkup(createElement(QueryClientProvider, { client },
        createElement(MemoryRouter, { initialEntries: ["/reflex"] },
          createElement(ReflexAudit, { language, sessionId: "sess-null", request: () => { throw new Error("cached") } }),
        ),
      ))
      assert.ok(html.includes(language === "en" ? "No shared rule" : "无共同可比较规则"))
      assert.ok(html.includes("<dd class=\"mt-1 font-mono text-lg font-medium tabular-nums\">—</dd>"))
      assert.ok(html.includes(language === "en" ? "Crude: +100.0 pp" : "粗汇总：+100.0 pp"))
    }
  } finally {
    client.clear()
    await server.close()
  }
})


test("reflex audit displays mixed_cohorts badge, warning note, and updated trial copy", async () => {
  const server = await createTestServer({ server: { middlewareMode: true }, appType: "custom" })
  const client = new QueryClient({ defaultOptions: { queries: { staleTime: Infinity, retry: false } } })
  try {
    const { ReflexAudit } = await server.ssrLoadModule("/src/components/reflex-audit.tsx")
    const emptyArm = {
      root_tasks: 30,
      settled_root_tasks: 30,
      exposed_root_tasks: 10,
      delivered_root_tasks: 10,
      settled_idle_n: 28,
      blocked_n: 1,
      stopped_n: 0,
      failed_n: 1,
      running_n: 0,
      settled_idle_rate: 28 / 30,
      blocked_rate: 1 / 30,
      stopped_rate: 0,
      failed_rate: 1 / 30,
      cost_complete_settled_root_tasks: 30,
      cost_incomplete_settled_root_tasks: 0,
      known_total_cost_usd: 3.0,
      mean_cost_usd: 0.1,
      median_cost_usd: 0.1,
      p90_cost_usd: 0.15,
      cost_coverage_rate: 1.0,
      mean_requests: 3.0,
      mean_inference_secs: 4.0,
      mean_subthreads: 0,
      mean_worker_calls: 1,
      worker_call_failure_rate: 0.1,
      total_tokens: 10000,
      mean_tokens: 333,
      cache_hit_rate: 0.5,
      delivered_hints: 10,
      shadow_withheld_hints: 0,
      dropped_stale_hints: 0,
    }
    client.setQueryData(["reflex-audit", "sess-mixed", "30d"], {
      enabled: true,
      shadow_rate: 0.2,
      window: "30d",
      generated_at: 1789373448,
      pack_id: "cybion-builtin-reflexes-v1",
      pack_hash: "abc",
      pack_source: "builtin",
      rules: [],
      audit: {
        pack_id: "cybion-builtin-reflexes-v1",
        pack_hash: "abc",
        tapes_analyzed: 0,
        total_delivered: 0,
        total_shadow_withheld: 0,
        total_dropped_stale: 0,
        treatment_repeat_rate: null,
        shadow_repeat_rate: null,
        repeat_rate_reduction: null,
        stratified_repeat_reduction: null,
        estimated_prevented_repeats: 0,
        receipts: { break_out: 0, ignored: 0, backfire: 0, inconclusive: 0, delayed_relapse: 0, truncated: 0 },
        rules: [],
      },
      h2: {
        min_settled_per_arm: 30,
        status: "mixed_cohorts",
        mixed_shadow_rates: true,
        total_eligible_root_tasks_in_window: 60,
        truncated: false,
        treatment: emptyArm,
        shadow_control: { ...emptyArm, delivered_root_tasks: 0, delivered_hints: 0, shadow_withheld_hints: 10 },
        mean_cost_delta_usd: null,
        mean_cost_delta_pct: null,
        median_cost_delta_usd: null,
        settled_idle_rate_delta: null,
        mean_inference_secs_delta: null,
        unassigned_root_tasks_in_window: 0,
        legacy_ineligible_root_tasks_in_window: 0,
        includes_offline_amortization: false,
      },
      recent_events: [],
      evolution: {
        auto_train_enabled: true,
        last_run_at: 1789373400,
        last_consolidate_at: 1789373400,
        active_rules: 3,
        candidate_rules: 1,
        pruned_rules: 0,
        learned_rules: 1,
        uncovered_pain_points: [],
        recent_evolution: [],
      },
    })
    for (const language of ["en", "zh"] as const) {
      const html = renderToStaticMarkup(createElement(QueryClientProvider, { client },
        createElement(MemoryRouter, { initialEntries: ["/reflex"] },
          createElement(ReflexAudit, { language, sessionId: "sess-mixed", request: () => { throw new Error("cached") } }),
        ),
      ))
      assert.ok(html.includes(language === "en" ? "Mixed assignment rates (deltas suppressed)" : "混合分配率队列（已隐藏净差）"))
      assert.ok(html.includes(language === "en" ? "Simpson&#x27;s paradox" : "辛普森悖论"))
      assert.ok(html.includes(language === "en" ? "In trial (target 50% shadow)" : "试跑中（目标 50% 留空）"))
      assert.ok(html.includes("max(root_shadow, target)"))
    }
  } finally {
    client.clear()
    await server.close()
  }
})

test("reflex audit renders pure SVG Sankey flow, Bayesian apply_prob progress, 3+1 outcomes, and read-only decision engine badge in en & zh", async () => {
  const server = await createTestServer({ server: { middlewareMode: true }, appType: "custom" })
  const client = new QueryClient({ defaultOptions: { queries: { staleTime: Infinity, retry: false } } })
  try {
    const { ReflexAudit } = await server.ssrLoadModule("/src/components/reflex-audit.tsx")
    const flow = {
      total_triggered: 25,
      dropped_stale: 2,
      delivered_t: 14,
      withheld_c: 9,
      withheld_root_control: 4,
      withheld_bayesian: 5,
      t_pending_cooldown: 2,
      t_unobservable: 1,
      t_resolved: 9,
      t_stuck: 1,
      t_derailed: 1,
      c_pending_cooldown: 1,
      c_unobservable: 1,
      c_resolved: 2,
      c_stuck: 4,
      c_derailed: 1,
      bayesian_updated_t: 11,
      bayesian_updated_c: 7,
    }
    client.setQueryData(["reflex-audit", "sess-bayes", "30d"], {
      enabled: true,
      shadow_rate: 0.2,
      window: "30d",
      generated_at: 1789373448,
      pack_id: "cybion-builtin-reflexes-v1",
      pack_hash: "abc",
      pack_source: "evolved",
      rules: [
        {
          id: "github-403-use-gh",
          description: "Switch curl to gh api",
          prompt: "Use gh api instead.",
          max_lag: 4,
          refractory_events: 8,
          max_fires_per_session: 1,
          origin: "builtin",
          stage: "active",
          shadow_rate: 0.2,
          apply_prob: 0.824,
          p_better: 0.824,
        },
      ],
      audit: {
        pack_id: "cybion-builtin-reflexes-v1",
        pack_hash: "abc",
        tapes_analyzed: 20,
        total_delivered: 14,
        total_shadow_withheld: 9,
        total_dropped_stale: 2,
        treatment_repeat_rate: 0.1,
        shadow_repeat_rate: 0.5,
        repeat_rate_reduction: 0.4,
        stratified_repeat_reduction: 0.4,
        estimated_prevented_repeats: 5.0,
        receipts: { break_out: 9, ignored: 1, backfire: 1, inconclusive: 0, delayed_relapse: 0, truncated: 0 },
        rules: [],
      },
      recent_events: [],
      bayesian_audit: {
        engine: {
          configured_model: "jev-1.16",
          fallback_model: "gemini-decision-1",
          last_model_used: "jev-1.16",
          norm_configured: true,
          cooldown_secs: 86400,
          total_decision_calls: 18,
          total_cost_usd: 0.0042,
        },
        sankey: flow,
        rules: [
          {
            rule_id: "github-403-use-gh",
            stage: "active",
            origin: "builtin",
            apply_prob: 0.824,
            prior_apply_prob: 0.5,
            p_better: 0.824,
            p_derail_t_gt_c: 0.21,
            alpha_t: 10.5,
            beta_t: 4.5,
            alpha_c: 4.0,
            beta_c: 7.0,
            n_t: 11,
            n_c: 7,
            resolved_rate_t: 9 / 11,
            resolved_rate_c: 2 / 7,
            derail_rate_t: 1 / 11,
            derail_rate_c: 1 / 7,
            window_delivered_t: 14,
            window_withheld_c: 9,
            window_pending_cooldown: 3,
            window_unobservable: 2,
            window_resolved: 11,
            window_stuck: 5,
            window_derailed: 2,
            resolved_sum: 11.0,
            stuck_sum: 5.0,
            derailed_sum: 2.0,
            unobservable_n: 2,
            sankey: flow,
          },
          {
            rule_id: "bad-harmful-rule",
            stage: "pruned",
            origin: "learned",
            apply_prob: 0,
            prior_apply_prob: 0.5,
            p_better: 0.02,
            p_derail_t_gt_c: 0.96,
            alpha_t: 2.2,
            beta_t: 14.0,
            alpha_c: 6.0,
            beta_c: 3.0,
            n_t: 5,
            n_c: 5,
            resolved_rate_t: 0.1,
            resolved_rate_c: 0.8,
            derail_rate_t: 0.45,
            derail_rate_c: 0.04,
            window_delivered_t: 0,
            window_withheld_c: 0,
            window_pending_cooldown: 0,
            window_unobservable: 0,
            window_resolved: 0,
            window_stuck: 0,
            window_derailed: 0,
            resolved_sum: 4.5,
            stuck_sum: 2.0,
            derailed_sum: 2.5,
            unobservable_n: 0,
            pruned_reason: "Bayesian auto-prune harmful",
            sankey: { ...flow, total_triggered: 0 },
          },
        ],
      },
    })

    for (const language of ["en", "zh"] as const) {
      const html = renderToStaticMarkup(createElement(QueryClientProvider, { client },
        createElement(MemoryRouter, { initialEntries: ["/reflex"] },
          createElement(ReflexAudit, { language, sessionId: "sess-bayes", request: () => { throw new Error("cached") } }),
        ),
      ))
      assert.ok(html.includes("<svg"))
      assert.ok(html.includes("<path"))
      assert.ok(html.includes("jev-1.16"))
      assert.ok(html.includes("$0.0042"))
      assert.ok(html.includes("24h"))
      assert.ok(html.includes("50% → 82.4%"))
      assert.ok(html.includes("11 / 7"))
      assert.ok(html.includes("11 / 5 / 2 / 2 / 3"))
      assert.ok(html.includes(language === "en" ? "0% (Pruned)" : "0%（已淘汰）"))
      assert.ok(html.includes(language === "en" ? "Bayesian Evaluation Flow (Sankey)" : "贝叶斯自适应评估流向（桑基图）"))
      assert.ok(!html.includes("NaN"))
    }
  } finally {
    client.clear()
    await server.close()
  }
})
