import assert from "node:assert/strict"
import test from "node:test"
import { createElement } from "react"
import { renderToStaticMarkup } from "react-dom/server"
import { MemoryRouter } from "react-router-dom"
import { QueryClient, QueryClientProvider } from "@tanstack/react-query"
import { createTestServer } from "./vite-server.ts"

const sampleFlow = {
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

test("reflex overview (/reflex) renders 4 clean modules, clickable arc links, H2 ITT, auto-learning links, and omits global Sankey / legacy tables in en & zh", async () => {
  const server = await createTestServer({ server: { middlewareMode: true }, appType: "custom" })
  const client = new QueryClient({ defaultOptions: { queries: { staleTime: Infinity, retry: false } } })
  try {
    const { ReflexAudit } = await server.ssrLoadModule("/src/components/reflex-audit.tsx")
    client.setQueryData(["reflex-audit", "sess-overview", "30d"], {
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
          description: "Switch unauthenticated curl to gh api",
          prompt: "Use gh api instead.",
          max_lag: 4,
          refractory_events: 8,
          max_fires_per_session: 1,
          origin: "builtin",
          stage: "active",
          shadow_rate: 0.2,
          apply_prob: 0.824,
          p_better: 0.912,
        },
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
          apply_prob: 0.5,
          p_better: 0.5,
        },
        {
          id: "bad-harmful-rule",
          description: "Harmful rule auto-pruned",
          prompt: "Bad advice.",
          max_lag: 4,
          refractory_events: 8,
          max_fires_per_session: 1,
          origin: "learned",
          stage: "pruned",
          shadow_rate: 0.5,
          apply_prob: 0,
          p_better: 0.02,
          pruned_reason: "Bayesian auto-prune harmful",
        },
      ],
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
      recent_events: [],
      evolution: {
        auto_train_enabled: true,
        last_run_at: 1789373400,
        last_consolidate_at: 1789373400,
        active_rules: 1,
        candidate_rules: 1,
        pruned_rules: 1,
        learned_rules: 2,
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
            summary: "offline replay passed (hit=3/3, fp=0/4) -> candidate",
          },
        ],
      },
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
        sankey: sampleFlow,
        rules: [
          {
            rule_id: "github-403-use-gh",
            stage: "active",
            origin: "builtin",
            apply_prob: 0.824,
            prior_apply_prob: 0.5,
            p_better: 0.912,
            p_derail_t_gt_c: 0.12,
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
            sankey: sampleFlow,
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
            sankey: { ...sampleFlow, total_triggered: 0 },
          },
        ],
      },
    })

    for (const language of ["en", "zh"] as const) {
      const html = renderToStaticMarkup(createElement(QueryClientProvider, { client },
        createElement(MemoryRouter, { initialEntries: ["/reflex"] },
          createElement(ReflexAudit, { language, sessionId: "sess-overview", request: () => { throw new Error("cached") } }),
        ),
      ))
      // Module 1: top status bar & KPIs
      assert.ok(html.includes("jev-1.16"))
      assert.ok(html.includes("$0.0042"))
      assert.ok(html.includes("24h"))
      // Module 2: Reflex arcs list with clickable links & Bayesian metrics
      assert.match(html, /href="\/reflex\/github-403-use-gh"/)
      assert.match(html, /href="\/reflex\/learned-pnpm-path"/)
      assert.match(html, /href="\/reflex\/bad-harmful-rule"/)
      assert.ok(html.includes("50% → 82.4%"))
      assert.ok(html.includes("11 / 7"))
      assert.ok(html.includes(language === "en" ? "Effective · Scaling up" : "有效放量中"))
      assert.ok(html.includes(language === "en" ? "Harmful · Pruned" : "有害已淘汰"))
      assert.ok(html.includes(language === "en" ? "0% (Pruned)" : "0%（已淘汰）"))
      // Module 3: H2 ITT
      assert.ok(html.includes("24 / 22 / 9 / 8"))
      assert.ok(html.includes("-$0.0300 (-21.4%)"))
      assert.ok(html.includes(language === "en" ? "H2 Root-Task End-to-End ITT Comparison" : "H2 根任务级端到端 ITT 对比"))
      // Module 4: Auto-learning & uncovered pain points
      assert.ok(html.includes("zsh:#: command not found: pnpm"))
      // Removed clutter must NOT exist on overview page
      assert.ok(!html.includes("Bayesian Evaluation Flow (Sankey)"))
      assert.ok(!html.includes("贝叶斯自适应评估流向（桑基图）"))
      assert.ok(!html.includes("Honest 6-way receipts"))
      assert.ok(!html.includes("诚实六分类收据"))
      assert.ok(!html.includes("Rule exploratory comparison"))
      assert.ok(!html.includes("规则探索性对照表"))
      assert.ok(!html.includes("NaN"))
    }
  } finally {
    client.clear()
    await server.close()
  }
})

test("reflex overview displays mixed_cohorts badge and Simpson paradox note in en & zh", async () => {
  const server = await createTestServer({ server: { middlewareMode: true }, appType: "custom" })
  const client = new QueryClient({ defaultOptions: { queries: { staleTime: Infinity, retry: false } } })
  try {
    const { ReflexAudit } = await server.ssrLoadModule("/src/components/reflex-audit.tsx")
    const emptyArm = {
      root_tasks: 30, settled_root_tasks: 30, exposed_root_tasks: 10, delivered_root_tasks: 10,
      settled_idle_n: 28, blocked_n: 1, stopped_n: 0, failed_n: 1, running_n: 0,
      settled_idle_rate: 28 / 30, blocked_rate: 1 / 30, stopped_rate: 0, failed_rate: 1 / 30,
      cost_complete_settled_root_tasks: 30, cost_incomplete_settled_root_tasks: 0,
      known_total_cost_usd: 3.0, mean_cost_usd: 0.1, median_cost_usd: 0.1, p90_cost_usd: 0.15,
      cost_coverage_rate: 1.0, mean_requests: 3.0, mean_inference_secs: 4.0, mean_subthreads: 0,
      mean_worker_calls: 1, worker_call_failure_rate: 0.1, total_tokens: 10000, mean_tokens: 333,
      cache_hit_rate: 0.5, delivered_hints: 10, shadow_withheld_hints: 0, dropped_stale_hints: 0,
    }
    client.setQueryData(["reflex-audit", "sess-mixed", "30d"], {
      enabled: true, shadow_rate: 0.2, window: "30d", generated_at: 1789373448,
      pack_id: "cybion-builtin-reflexes-v1", pack_hash: "abc", pack_source: "builtin",
      rules: [], recent_events: [],
      h2: {
        min_settled_per_arm: 30, status: "mixed_cohorts", mixed_shadow_rates: true,
        total_eligible_root_tasks_in_window: 60, truncated: false,
        treatment: emptyArm,
        shadow_control: { ...emptyArm, delivered_root_tasks: 0, delivered_hints: 0, shadow_withheld_hints: 10 },
        mean_cost_delta_usd: null, mean_cost_delta_pct: null, median_cost_delta_usd: null,
        settled_idle_rate_delta: null, mean_inference_secs_delta: null,
        unassigned_root_tasks_in_window: 0, legacy_ineligible_root_tasks_in_window: 0,
        includes_offline_amortization: false,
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
    }
  } finally {
    client.clear()
    await server.close()
  }
})

test("reflex rule detail (/reflex/:ruleId) renders breadcrumb, effectiveness verdict, per-arc Sankey, anatomy, triggers, and evolution in en & zh", async () => {
  const server = await createTestServer({ server: { middlewareMode: true }, appType: "custom" })
  const client = new QueryClient({ defaultOptions: { queries: { staleTime: Infinity, retry: false } } })
  try {
    const { ReflexRuleDetail } = await server.ssrLoadModule("/src/components/reflex-rule-detail.tsx")
    client.setQueryData(["reflex-rule-detail", "sess-detail", "learned-pnpm-path", "30d"], {
      enabled: true,
      shadow_rate: 0.2,
      window: "30d",
      generated_at: 1789373448,
      pack_id: "cybion-builtin-reflexes-v1",
      pack_hash: "abc",
      pack_source: "evolved",
      rule: {
        id: "learned-pnpm-path",
        description: "Prepend homebrew bin before running pnpm",
        condition: {
          type: "all",
          conditions: [
            { type: "event_kind", kind: "tool_result" },
            { type: "tool_name", tool: "bash" },
            { type: "exit_non_zero" },
            { type: "stderr_regex", pattern: "command not found: pnpm" },
          ],
        },
        prompt: "Prepend /opt/homebrew/bin before running pnpm.",
        max_lag: 4,
        refractory_events: 8,
        max_fires_per_session: 2,
        origin: "learned",
        stage: "active",
        apply_prob: 0.824,
        p_better: 0.912,
        created_at: 1789370000,
        updated_at: 1789373400,
        source_cluster_id: "cluster-pnpm-127",
        offline_replay: {
          target_tapes: 5,
          target_hits: 4,
          hit_rate: 0.8,
          clean_tapes: 20,
          clean_fp_tapes: 1,
          false_positive_rate: 0.05,
        },
        bayesian: {
          alpha_t: 10.5, beta_t: 4.5, alpha_c: 4.0, beta_c: 7.0,
          derailed_alpha_t: 1.5, derailed_beta_t: 11.5, derailed_alpha_c: 1.8, derailed_beta_c: 10.2,
          n_t: 11, n_c: 7,
          resolved_sum_t: 9.0, stuck_sum_t: 1.0, derailed_sum_t: 1.0,
          resolved_sum_c: 2.0, stuck_sum_c: 4.0, derailed_sum_c: 1.0,
          unobservable_n: 2, pending_cooldown_n: 3,
        },
      },
      bayesian_rule: {
        rule_id: "learned-pnpm-path",
        stage: "active",
        origin: "learned",
        apply_prob: 0.824,
        prior_apply_prob: 0.5,
        p_better: 0.912,
        p_derail_t_gt_c: 0.14,
        alpha_t: 10.5, beta_t: 4.5, alpha_c: 4.0, beta_c: 7.0,
        n_t: 11, n_c: 7,
        resolved_rate_t: 9 / 11, resolved_rate_c: 2 / 7,
        derail_rate_t: 1 / 11, derail_rate_c: 1 / 7,
        window_delivered_t: 14, window_withheld_c: 9, window_pending_cooldown: 3,
        window_unobservable: 2, window_resolved: 11, window_stuck: 5, window_derailed: 2,
        resolved_sum: 11.0, stuck_sum: 5.0, derailed_sum: 2.0, unobservable_n: 2,
        sankey: sampleFlow,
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
          apply_prob: 0.824,
        },
      ],
      evolution_events: [
        {
          timestamp: 1789373400,
          kind: "promoted_active",
          rule_id: "learned-pnpm-path",
          summary: "Bayesian posterior P(T>C)=91.2% promoted to active",
        },
      ],
    })

    for (const language of ["en", "zh"] as const) {
      const html = renderToStaticMarkup(createElement(QueryClientProvider, { client },
        createElement(MemoryRouter, { initialEntries: ["/reflex/learned-pnpm-path"] },
          createElement(ReflexRuleDetail, {
            ruleId: "learned-pnpm-path",
            language,
            sessionId: "sess-detail",
            request: () => { throw new Error("cached") },
          }),
        ),
      ))
      // Breadcrumb
      assert.match(html, /href="\/reflex"/)
      assert.ok(html.includes("learned-pnpm-path"))
      // Effectiveness verdict & scale
      assert.ok(html.includes(language === "en" ? "50% prior → 82.4%" : "50% 先验 → 当前 82.4%"))
      assert.ok(html.includes("91.2%"))
      assert.ok(html.includes("Beta(10.50, 4.50)"))
      assert.ok(html.includes("Beta(4.00, 7.00)"))
      // Per-arc Sankey SVG without global selector
      assert.ok(html.includes("<svg"))
      assert.ok(html.includes("<path"))
      assert.ok(!html.includes("All rules"))
      assert.ok(!html.includes("全部规则"))
      // Anatomy
      assert.ok(html.includes("stderr ~ /command not found: pnpm/"))
      assert.ok(html.includes("Prepend /opt/homebrew/bin before running pnpm."))
      assert.ok(html.includes("cluster-pnpm-127"))
      assert.ok(html.includes("4/5 (80.0%)"))
      // Triggers & dual jump links
      assert.match(html, /href="\/threads\/th-reflex-1\?record=908777"/)
      assert.match(html, /href="\/archive\?id=908777"/)
      assert.ok(html.includes("#908777"))
      // Evolution history
      assert.ok(html.includes("Bayesian posterior P(T&gt;C)=91.2% promoted to active"))
      assert.ok(!html.includes("NaN"))
    }
  } finally {
    client.clear()
    await server.close()
  }
})

test("reflex rule detail renders pruned alert banner and friendly 404 empty state in en & zh", async () => {
  const server = await createTestServer({ server: { middlewareMode: true }, appType: "custom" })
  const client = new QueryClient({ defaultOptions: { queries: { staleTime: Infinity, retry: false } } })
  try {
    const { ReflexRuleDetail } = await server.ssrLoadModule("/src/components/reflex-rule-detail.tsx")

    // Pruned rule case
    client.setQueryData(["reflex-rule-detail", "sess-pruned", "bad-rule", "30d"], {
      enabled: true, shadow_rate: 0.2, window: "30d", generated_at: 1789373448,
      pack_id: "cybion-builtin-reflexes-v1", pack_hash: "abc", pack_source: "evolved",
      rule: {
        id: "bad-rule",
        description: "Harmful rule",
        prompt: "Bad advice",
        max_lag: 4, refractory_events: 8, max_fires_per_session: 1,
        origin: "learned", stage: "pruned", apply_prob: 0, p_better: 0.02,
        pruned_reason: "Bayesian auto-prune harmful (P(derail T>C)=96.0%)",
      },
      bayesian_rule: null,
      recent_events: [],
      evolution_events: [],
    })

    for (const language of ["en", "zh"] as const) {
      const html = renderToStaticMarkup(createElement(QueryClientProvider, { client },
        createElement(MemoryRouter, { initialEntries: ["/reflex/bad-rule"] },
          createElement(ReflexRuleDetail, {
            ruleId: "bad-rule",
            language,
            sessionId: "sess-pruned",
            request: () => { throw new Error("cached") },
          }),
        ),
      ))
      assert.ok(html.includes("Bayesian auto-prune harmful"))
      assert.ok(html.includes(language === "en" ? "This reflex arc has been automatically pruned" : "该反射弧已被自动淘汰"))
    }

    // 404 Not Found case
    const err404 = Object.assign(new Error("reflex rule `missing-arc` not found"), { status: 404 })
    const notFoundClient = new QueryClient({ defaultOptions: { queries: { staleTime: Infinity, retry: false, enabled: false } } })
    notFoundClient.getQueryCache().build(notFoundClient, {
      queryKey: ["reflex-rule-detail", "sess-404", "missing-arc", "30d"],
    }).setState({ status: "error", error: err404, errorUpdatedAt: Date.now(), fetchStatus: "idle" })

    for (const language of ["en", "zh"] as const) {
      const html = renderToStaticMarkup(createElement(QueryClientProvider, { client: notFoundClient },
        createElement(MemoryRouter, { initialEntries: ["/reflex/missing-arc"] },
          createElement(ReflexRuleDetail, {
            ruleId: "missing-arc",
            language,
            sessionId: "sess-404",
            request: () => { throw err404 },
          }),
        ),
      ))
      assert.ok(html.includes(language === "en" ? "Reflex arc not found" : "未找到该反射弧"))
      assert.ok(html.includes("missing-arc"))
      assert.match(html, /href="\/reflex"/)
    }
    notFoundClient.clear()
  } finally {
    client.clear()
    await server.close()
  }
})

test("reflex arc card renders full nested condition AST and primitive detectors in en & zh", async () => {
  const server = await createTestServer({ server: { middlewareMode: true }, appType: "custom" })
  try {
    const { ReflexArcCard } = await server.ssrLoadModule("/src/components/reflex-arc-card.tsx")
    const learnedRule = {
      id: "learned-complex-arc",
      description: "Break out of repeated bash pnpm/path failures",
      condition: {
        type: "all",
        conditions: [
          { type: "event_kind", kind: "tool_result" },
          { type: "tool_name", tool: "bash" },
          { type: "exit_non_zero" },
          {
            type: "any",
            conditions: [
              { type: "stderr_regex", pattern: "command not found: pnpm" },
              { type: "consecutive_failures", min_count: 4, tool: "bash" },
              { type: "repeated_error_signature", min_count: 3, window_events: 24 },
              { type: "target_churn", min_touches: 5, window_events: 24 },
              { type: "min_steps", min_events: 6 },
              { type: "lexical_score", threshold: 2.5, scope: "window", terms: [{ term: "timeout", weight: 1.5 }] },
            ],
          },
          { type: "not", condition: { type: "exit_code", code: 0 } },
        ],
      },
      prompt: "Prepend /opt/homebrew/bin before running pnpm.",
      max_lag: 4, refractory_events: 8, max_fires_per_session: 2,
      origin: "learned", stage: "candidate", apply_prob: 0.785, p_better: 0.812,
      source_cluster_id: "cluster-pnpm-127",
    }
    for (const language of ["en", "zh"] as const) {
      const html = renderToStaticMarkup(createElement(ReflexArcCard, { rule: learnedRule, language }))
      assert.ok(html.includes("learned-complex-arc"))
      assert.ok(html.includes("AND"))
      assert.ok(html.includes("OR"))
      assert.ok(html.includes("NOT"))
      assert.ok(html.includes("timeout×1.5"))
      assert.ok(html.includes("cluster-pnpm-127"))
    }
  } finally {
    await server.close()
  }
})

test("reflex arc card and rule detail render DSL v1 primitives (count, sequence/unless, metric_gte, pre_compaction_error_repeat) plus cancel_if and decision_gate in en & zh", async () => {
  const server = await createTestServer({ server: { middlewareMode: true }, appType: "custom" })
  const client = new QueryClient({ defaultOptions: { queries: { staleTime: Infinity, retry: false } } })
  try {
    const { ReflexArcCard } = await server.ssrLoadModule("/src/components/reflex-arc-card.tsx")
    const { ReflexRuleDetail } = await server.ssrLoadModule("/src/components/reflex-rule-detail.tsx")

    const dslV1Rule = {
      id: "dsl-v1-showcase-arc",
      description: "Showcase all Reflex DSL v1 primitives, cancel_if and decision_gate",
      condition: {
        type: "all",
        conditions: [
          {
            type: "count",
            min_count: 3,
            within_events: 8,
            condition: { type: "exit_non_zero" },
          },
          {
            type: "sequence",
            within_events: 15,
            steps: [
              { type: "args_regex", pattern: "git commit" },
              { type: "args_regex", pattern: "git push" },
            ],
            unless: { type: "args_regex", pattern: "cargo test" },
          },
          { type: "metric_gte", field: "duration_ms", value: 180000 },
          { type: "metric_gte", field: "args_bytes", value: 4096 },
          { type: "metric_gte", field: "subthread_count", value: 4 },
          { type: "metric_gte", field: "compaction_count", value: 2 },
          { type: "metric_gte", field: "turn_cost_usd", value: 1.5 },
          { type: "metric_gte", field: { preset_count: { preset: "reviewer" } }, value: 3 },
          { type: "pre_compaction_error_repeat" },
        ],
      },
      cancel_if: {
        type: "all",
        conditions: [
          { type: "event_kind", kind: "tool_result" },
          { type: "exit_code", code: 0 },
        ],
      },
      decision_gate: {
        question: "Is the agent stuck thrashing in circles rather than making TDD progress?",
        threshold: 0.65,
      },
      prompt: "Repeated errors on `{target}` ({count} times, {duration_s}s).",
      max_lag: 4,
      refractory_events: 12,
      max_fires_per_session: 2,
      origin: "builtin",
      stage: "active",
      shadow_rate: 0.2,
      apply_prob: 0.5,
      p_better: 0.5,
    }

    client.setQueryData(["reflex-rule-detail", "sess-dsl-v1", "dsl-v1-showcase-arc", "30d"], {
      enabled: true,
      window: "30d",
      generated_at: 1789373448,
      rule: dslV1Rule,
      bayesian_rule: {
        rule_id: "dsl-v1-showcase-arc",
        stage: "active",
        origin: "builtin",
        apply_prob: 0.5,
        p_better: 0.5,
        p_derail_higher: 0.5,
        n_t: 0,
        n_c: 0,
        alpha_t: 2,
        beta_t: 2,
        alpha_c: 2,
        beta_c: 2,
        resolved_rate_t: null,
        stuck_rate_t: null,
        derailed_rate_t: null,
        resolved_rate_c: null,
        stuck_rate_c: null,
        derailed_rate_c: null,
        pending_cooldown_n: 0,
        unobservable_n: 0,
        flow: sampleFlow,
      },
      recent_events: [],
      evolution_events: [],
    })

    for (const language of ["en", "zh"] as const) {
      const cardHtml = renderToStaticMarkup(createElement(ReflexArcCard, { rule: dslV1Rule, language }))
      const detailHtml = renderToStaticMarkup(
        createElement(
          QueryClientProvider,
          { client },
          createElement(
            MemoryRouter,
            { initialEntries: ["/reflex/dsl-v1-showcase-arc"] },
            createElement(ReflexRuleDetail, {
              ruleId: "dsl-v1-showcase-arc",
              language,
              sessionId: "sess-dsl-v1",
              request: () => {
                throw new Error("cached")
              },
            }),
          ),
        ),
      )

      for (const html of [cardHtml, detailHtml]) {
        assert.ok(html.includes("COUNT"))
        assert.ok(html.includes("SEQUENCE"))
        assert.ok(html.includes("UNLESS"))
        assert.ok(html.includes("180,000 ms (180s)"))
        assert.ok(html.includes("4,096 B (4 KiB)"))
        assert.ok(html.includes("reviewer"))
        assert.ok(html.includes("$1.50"))
        assert.ok(
          html.includes(
            language === "en"
              ? "Repeats an error signature already seen before compaction"
              : "复现了上下文压缩前已出现过的报错签名",
          ),
        )
        assert.ok(html.includes(language === "en" ? "Auto-Cancel Condition" : "自动撤销条件"))
        assert.ok(html.includes(language === "en" ? "Async Decision Gate" : "异步决策门禁"))
        assert.ok(html.includes("65.0%"))
        assert.ok(html.includes("Is the agent stuck thrashing in circles rather than making TDD progress?"))
      }
    }
  } finally {
    client.clear()
    await server.close()
  }
})
