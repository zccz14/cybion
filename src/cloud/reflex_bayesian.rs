//! Per-rule two-arm Bayesian adaptive scheduling and auto-pruning for Reflex v1.
//!
//! Each rule maintains symmetric weak Beta priors for its delivered arm (`T`)
//! and withheld control arm (`C`): `Beta(2, 2)` vs `Beta(2, 2)`, which gives
//! an exact 50% initial application probability `P(theta_T > theta_C) = 0.50`.
//!
//! Soft probabilistic outcomes from the blinded decision model (`resolved`,
//! `stuck`, `derailed`) update the posteriors with heavy derailment penalty
//! (`HARM_PENALTY = 2.5`), local efficiency discounting, and effective sample
//! weight capping (`<= 60.0`) so stale rules naturally decay when base models
//! improve.

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

pub(super) const PRIOR_ALPHA: f64 = 2.0;
pub(super) const PRIOR_BETA: f64 = 2.0;
pub(super) const DERAILED_PRIOR_ALPHA: f64 = 1.0;
pub(super) const DERAILED_PRIOR_BETA: f64 = 9.0;
pub(super) const HARM_PENALTY: f64 = 2.5;
pub(super) const MAX_EFFECTIVE_SAMPLE_WEIGHT: f64 = 60.0;
pub(super) const MIN_APPLY_PROB: f64 = 0.05;
pub(super) const MAX_APPLY_PROB: f64 = 0.95;
pub(super) const PRIOR_APPLY_PROB: f64 = 0.50;

pub(super) const AUTO_PRUNE_MIN_ARM_N: usize = 4;
pub(super) const AUTO_PRUNE_MIN_TOTAL_N: usize = 10;
pub(super) const AUTO_PRUNE_NO_LIFT_P_BETTER: f64 = 0.05;
pub(super) const AUTO_PRUNE_DERAIL_MEAN_DIFF: f64 = 0.10;
pub(super) const AUTO_PRUNE_DERAIL_PROB: f64 = 0.90;
pub(super) const PROMOTE_CANDIDATE_P_BETTER: f64 = 0.85;

fn default_prior_alpha() -> f64 {
    PRIOR_ALPHA
}

fn default_prior_beta() -> f64 {
    PRIOR_BETA
}

fn default_derailed_prior_alpha() -> f64 {
    DERAILED_PRIOR_ALPHA
}

fn default_derailed_prior_beta() -> f64 {
    DERAILED_PRIOR_BETA
}

#[derive(Debug, Clone, Copy)]
pub(super) struct BayesianObservation {
    pub(super) is_treatment: bool,
    pub(super) p_resolved: f64,
    pub(super) p_stuck: f64,
    pub(super) p_derailed: f64,
    pub(super) harm_or_derail_prob: f64,
    pub(super) post_steps: usize,
    pub(super) post_inference_secs: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum AutoPruneReason {
    HarmfulDerail {
        derail_mean_t: f64,
        derail_mean_c: f64,
        p_derail_t_gt_c: f64,
        n_t: usize,
        n_c: usize,
    },
    NoLift {
        p_better: f64,
        n_t: usize,
        n_c: usize,
    },
}

impl AutoPruneReason {
    pub(super) fn evolution_kind(&self) -> &'static str {
        match self {
            Self::HarmfulDerail { .. } => "pruned_harmful",
            Self::NoLift { .. } => "pruned_no_lift",
        }
    }

    pub(super) fn summary(&self) -> String {
        match self {
            Self::HarmfulDerail {
                derail_mean_t,
                derail_mean_c,
                p_derail_t_gt_c,
                n_t,
                n_c,
            } => format!(
                "Bayesian auto-prune harmful (roots={n_t}/{n_c}, derail_t={:.1}%, derail_c={:.1}%, P(derail_T>C)={:.1}%)",
                derail_mean_t * 100.0,
                derail_mean_c * 100.0,
                p_derail_t_gt_c * 100.0
            ),
            Self::NoLift { p_better, n_t, n_c } => format!(
                "Bayesian auto-prune no-lift (roots={n_t}/{n_c}, P(T>C)={:.1}% < 5.0%)",
                p_better * 100.0
            ),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub(super) struct BayesianRuleState {
    #[serde(default = "default_prior_alpha")]
    pub(super) alpha_t: f64,
    #[serde(default = "default_prior_beta")]
    pub(super) beta_t: f64,
    #[serde(default = "default_prior_alpha")]
    pub(super) alpha_c: f64,
    #[serde(default = "default_prior_beta")]
    pub(super) beta_c: f64,
    #[serde(default = "default_derailed_prior_alpha")]
    pub(super) derailed_alpha_t: f64,
    #[serde(default = "default_derailed_prior_beta")]
    pub(super) derailed_beta_t: f64,
    #[serde(default = "default_derailed_prior_alpha")]
    pub(super) derailed_alpha_c: f64,
    #[serde(default = "default_derailed_prior_beta")]
    pub(super) derailed_beta_c: f64,
    #[serde(default)]
    pub(super) n_t: usize,
    #[serde(default)]
    pub(super) n_c: usize,
    #[serde(default)]
    pub(super) resolved_sum_t: f64,
    #[serde(default)]
    pub(super) stuck_sum_t: f64,
    #[serde(default)]
    pub(super) derailed_sum_t: f64,
    #[serde(default)]
    pub(super) resolved_sum_c: f64,
    #[serde(default)]
    pub(super) stuck_sum_c: f64,
    #[serde(default)]
    pub(super) derailed_sum_c: f64,
    #[serde(default)]
    pub(super) unobservable_n: usize,
    #[serde(default)]
    pub(super) baseline_steps_sum_c: f64,
    #[serde(default)]
    pub(super) baseline_steps_n_c: usize,
    #[serde(default)]
    pub(super) baseline_secs_sum_c: f64,
    #[serde(default)]
    pub(super) baseline_secs_n_c: usize,
    #[serde(default)]
    pub(super) baseline_steps_sum_all: f64,
    #[serde(default)]
    pub(super) baseline_steps_n_all: usize,
    #[serde(default)]
    pub(super) baseline_secs_sum_all: f64,
    #[serde(default)]
    pub(super) baseline_secs_n_all: usize,
}

impl Default for BayesianRuleState {
    fn default() -> Self {
        Self {
            alpha_t: PRIOR_ALPHA,
            beta_t: PRIOR_BETA,
            alpha_c: PRIOR_ALPHA,
            beta_c: PRIOR_BETA,
            derailed_alpha_t: DERAILED_PRIOR_ALPHA,
            derailed_beta_t: DERAILED_PRIOR_BETA,
            derailed_alpha_c: DERAILED_PRIOR_ALPHA,
            derailed_beta_c: DERAILED_PRIOR_BETA,
            n_t: 0,
            n_c: 0,
            resolved_sum_t: 0.0,
            stuck_sum_t: 0.0,
            derailed_sum_t: 0.0,
            resolved_sum_c: 0.0,
            stuck_sum_c: 0.0,
            derailed_sum_c: 0.0,
            unobservable_n: 0,
            baseline_steps_sum_c: 0.0,
            baseline_steps_n_c: 0,
            baseline_secs_sum_c: 0.0,
            baseline_secs_n_c: 0,
            baseline_steps_sum_all: 0.0,
            baseline_steps_n_all: 0,
            baseline_secs_sum_all: 0.0,
            baseline_secs_n_all: 0,
        }
    }
}

impl BayesianRuleState {
    pub(super) fn resolved_sum(&self) -> f64 {
        self.resolved_sum_t + self.resolved_sum_c
    }

    pub(super) fn stuck_sum(&self) -> f64 {
        self.stuck_sum_t + self.stuck_sum_c
    }

    pub(super) fn derailed_sum(&self) -> f64 {
        self.derailed_sum_t + self.derailed_sum_c
    }

    pub(super) fn resolved_rate_t(&self) -> Option<f64> {
        if self.n_t == 0 {
            None
        } else {
            Some((self.resolved_sum_t / self.n_t as f64).clamp(0.0, 1.0))
        }
    }

    pub(super) fn resolved_rate_c(&self) -> Option<f64> {
        if self.n_c == 0 {
            None
        } else {
            Some((self.resolved_sum_c / self.n_c as f64).clamp(0.0, 1.0))
        }
    }

    pub(super) fn derail_rate_t(&self) -> Option<f64> {
        if self.n_t == 0 {
            None
        } else {
            Some((self.derailed_sum_t / self.n_t as f64).clamp(0.0, 1.0))
        }
    }

    pub(super) fn derail_rate_c(&self) -> Option<f64> {
        if self.n_c == 0 {
            None
        } else {
            Some((self.derailed_sum_c / self.n_c as f64).clamp(0.0, 1.0))
        }
    }

    pub(super) fn p_better(&self) -> f64 {
        beta_gt_prob(self.alpha_t, self.beta_t, self.alpha_c, self.beta_c)
    }

    pub(super) fn apply_prob(&self) -> f64 {
        self.p_better().clamp(MIN_APPLY_PROB, MAX_APPLY_PROB)
    }

    pub(super) fn derail_mean_t(&self) -> f64 {
        let denom = self.derailed_alpha_t + self.derailed_beta_t;
        if denom <= 0.0 {
            0.0
        } else {
            (self.derailed_alpha_t / denom).clamp(0.0, 1.0)
        }
    }

    pub(super) fn derail_mean_c(&self) -> f64 {
        let denom = self.derailed_alpha_c + self.derailed_beta_c;
        if denom <= 0.0 {
            0.0
        } else {
            (self.derailed_alpha_c / denom).clamp(0.0, 1.0)
        }
    }

    pub(super) fn p_derail_t_gt_c(&self) -> f64 {
        beta_gt_prob(
            self.derailed_alpha_t,
            self.derailed_beta_t,
            self.derailed_alpha_c,
            self.derailed_beta_c,
        )
    }

    pub(super) fn record_unobservable(&mut self) {
        self.unobservable_n = self.unobservable_n.saturating_add(1);
    }

    pub(super) fn efficiency_weight(&self, post_steps: usize, post_inference_secs: f64) -> f64 {
        let ref_steps = if self.baseline_steps_n_c >= 2 {
            Some(self.baseline_steps_sum_c / self.baseline_steps_n_c as f64)
        } else if self.baseline_steps_n_all >= 2 {
            Some(self.baseline_steps_sum_all / self.baseline_steps_n_all as f64)
        } else {
            None
        };
        let ref_secs = if self.baseline_secs_n_c >= 2 {
            Some(self.baseline_secs_sum_c / self.baseline_secs_n_c as f64)
        } else if self.baseline_secs_n_all >= 2 {
            Some(self.baseline_secs_sum_all / self.baseline_secs_n_all as f64)
        } else {
            None
        };

        let ratio_steps = match ref_steps {
            Some(base) if base > 0.5 && post_steps > 0 => (post_steps as f64) / base,
            _ => 1.0,
        };
        let ratio_secs = match ref_secs {
            Some(base)
                if base > 1.0 && post_inference_secs.is_finite() && post_inference_secs > 0.0 =>
            {
                post_inference_secs / base
            }
            _ => 1.0,
        };
        let overhead = ratio_steps.max(ratio_secs);
        if overhead <= 2.0 || !overhead.is_finite() {
            1.0
        } else {
            (2.0 / overhead).clamp(0.5, 1.0)
        }
    }

    pub(super) fn record_observable(&mut self, obs: BayesianObservation) -> f64 {
        let p_resolved = obs.p_resolved.clamp(0.0, 1.0);
        let p_stuck = obs.p_stuck.clamp(0.0, 1.0);
        let p_derailed = obs.p_derailed.clamp(0.0, 1.0);
        let harm_signal = p_derailed.max(obs.harm_or_derail_prob.clamp(0.0, 1.0));
        let eff_weight = self.efficiency_weight(obs.post_steps, obs.post_inference_secs);

        let alpha_delta = eff_weight * p_resolved;
        let beta_delta = p_stuck + HARM_PENALTY * p_derailed;

        if obs.is_treatment {
            self.alpha_t += alpha_delta;
            self.beta_t += beta_delta;
            cap_beta_pair(
                &mut self.alpha_t,
                &mut self.beta_t,
                MAX_EFFECTIVE_SAMPLE_WEIGHT,
            );

            self.derailed_alpha_t += harm_signal;
            self.derailed_beta_t += 1.0 - harm_signal;
            cap_beta_pair(
                &mut self.derailed_alpha_t,
                &mut self.derailed_beta_t,
                MAX_EFFECTIVE_SAMPLE_WEIGHT,
            );

            self.n_t = self.n_t.saturating_add(1);
            self.resolved_sum_t += p_resolved;
            self.stuck_sum_t += p_stuck;
            self.derailed_sum_t += p_derailed;
        } else {
            self.alpha_c += alpha_delta;
            self.beta_c += beta_delta;
            cap_beta_pair(
                &mut self.alpha_c,
                &mut self.beta_c,
                MAX_EFFECTIVE_SAMPLE_WEIGHT,
            );

            self.derailed_alpha_c += harm_signal;
            self.derailed_beta_c += 1.0 - harm_signal;
            cap_beta_pair(
                &mut self.derailed_alpha_c,
                &mut self.derailed_beta_c,
                MAX_EFFECTIVE_SAMPLE_WEIGHT,
            );

            self.n_c = self.n_c.saturating_add(1);
            self.resolved_sum_c += p_resolved;
            self.stuck_sum_c += p_stuck;
            self.derailed_sum_c += p_derailed;

            if obs.post_steps > 0 {
                self.baseline_steps_sum_c += obs.post_steps as f64;
                self.baseline_steps_n_c = self.baseline_steps_n_c.saturating_add(1);
            }
            if obs.post_inference_secs.is_finite() && obs.post_inference_secs > 0.0 {
                self.baseline_secs_sum_c += obs.post_inference_secs;
                self.baseline_secs_n_c = self.baseline_secs_n_c.saturating_add(1);
            }
        }

        if obs.post_steps > 0 {
            self.baseline_steps_sum_all += obs.post_steps as f64;
            self.baseline_steps_n_all = self.baseline_steps_n_all.saturating_add(1);
        }
        if obs.post_inference_secs.is_finite() && obs.post_inference_secs > 0.0 {
            self.baseline_secs_sum_all += obs.post_inference_secs;
            self.baseline_secs_n_all = self.baseline_secs_n_all.saturating_add(1);
        }

        eff_weight
    }

    pub(super) fn check_auto_prune(&self) -> Option<AutoPruneReason> {
        if self.n_t < AUTO_PRUNE_MIN_ARM_N
            || self.n_c < AUTO_PRUNE_MIN_ARM_N
            || self.n_t.saturating_add(self.n_c) < AUTO_PRUNE_MIN_TOTAL_N
        {
            return None;
        }
        let derail_mean_t = self.derail_mean_t();
        let derail_mean_c = self.derail_mean_c();
        let p_derail_t_gt_c = self.p_derail_t_gt_c();
        if derail_mean_t - derail_mean_c > AUTO_PRUNE_DERAIL_MEAN_DIFF
            && p_derail_t_gt_c >= AUTO_PRUNE_DERAIL_PROB
        {
            return Some(AutoPruneReason::HarmfulDerail {
                derail_mean_t,
                derail_mean_c,
                p_derail_t_gt_c,
                n_t: self.n_t,
                n_c: self.n_c,
            });
        }
        let p_better = self.p_better();
        if p_better < AUTO_PRUNE_NO_LIFT_P_BETTER {
            return Some(AutoPruneReason::NoLift {
                p_better,
                n_t: self.n_t,
                n_c: self.n_c,
            });
        }
        None
    }

    pub(super) fn should_promote_candidate(&self) -> bool {
        self.n_t >= AUTO_PRUNE_MIN_ARM_N
            && self.n_c >= AUTO_PRUNE_MIN_ARM_N
            && self.n_t.saturating_add(self.n_c) >= AUTO_PRUNE_MIN_TOTAL_N
            && self.p_better() >= PROMOTE_CANDIDATE_P_BETTER
            && self.check_auto_prune().is_none()
    }
}

fn cap_beta_pair(alpha: &mut f64, beta: &mut f64, max_weight: f64) {
    let total = *alpha + *beta;
    if total > max_weight && total.is_finite() {
        let scale = max_weight / total;
        *alpha = (*alpha * scale).max(1e-6);
        *beta = (*beta * scale).max(1e-6);
    }
}

/// Deterministic root-session-level hash for inner Bayesian treatment
/// application (`should_apply`), independent of the outer root `ShadowControl`
/// hash so both layers stay orthogonal.
pub(super) fn should_apply_bayesian(
    root_session_key: &str,
    rule_id: &str,
    apply_prob: f64,
) -> bool {
    if !apply_prob.is_finite() || apply_prob <= 0.0 {
        return false;
    }
    if apply_prob >= 1.0 {
        return true;
    }
    let mut hasher = Sha256::new();
    hasher.update(b"reflex-bayesian-apply-v1\0");
    hasher.update(root_session_key.as_bytes());
    hasher.update(b"\0");
    hasher.update(rule_id.as_bytes());
    let digest = hasher.finalize();
    let mut bytes = [0u8; 8];
    bytes.copy_from_slice(&digest[..8]);
    let raw = u64::from_be_bytes(bytes);
    let u = (raw as f64) / ((u64::MAX as f64) + 1.0);
    u < apply_prob
}

/// Deterministic numerical integration for `P(X > Y)` where
/// `X ~ Beta(alpha_t, beta_t)` and `Y ~ Beta(alpha_c, beta_c)`.
///
/// Uses the smooth substitution `x = sin^2(theta)` on `[0, pi/2]` so even
/// small shape parameters avoid endpoint singularities, paired with Lentz's
/// continued fraction for the regularized incomplete beta CDF `I_x(a_c, b_c)`.
pub(super) fn beta_gt_prob(alpha_t: f64, beta_t: f64, alpha_c: f64, beta_c: f64) -> f64 {
    let a_t = alpha_t.max(1e-6);
    let b_t = beta_t.max(1e-6);
    let a_c = alpha_c.max(1e-6);
    let b_c = beta_c.max(1e-6);
    if (a_t - a_c).abs() <= 1e-12 && (b_t - b_c).abs() <= 1e-12 {
        return 0.5;
    }

    let log_beta_t = ln_gamma(a_t) + ln_gamma(b_t) - ln_gamma(a_t + b_t);
    const STEPS: usize = 200;
    let half_pi = std::f64::consts::FRAC_PI_2;
    let d_theta = half_pi / (STEPS as f64);
    let mut sum = 0.0f64;

    for i in 0..STEPS {
        let theta = ((i as f64) + 0.5) * d_theta;
        let s = theta.sin();
        let c = theta.cos();
        let x = (s * s).clamp(1e-15, 1.0 - 1e-15);
        let log_weight = (2.0 * a_t - 1.0) * s.ln() + (2.0 * b_t - 1.0) * c.ln() - log_beta_t;
        let density = 2.0 * log_weight.exp();
        if density.is_finite() && density > 0.0 {
            let cdf_c = reg_incomplete_beta(x, a_c, b_c);
            sum += density * cdf_c;
        }
    }

    (sum * d_theta).clamp(0.0, 1.0)
}

fn reg_incomplete_beta(x: f64, a: f64, b: f64) -> f64 {
    if x <= 0.0 {
        return 0.0;
    }
    if x >= 1.0 {
        return 1.0;
    }
    let log_bt = ln_gamma(a + b) - ln_gamma(a) - ln_gamma(b) + a * x.ln() + b * (1.0 - x).ln();
    let bt = log_bt.exp();
    if x < (a + 1.0) / (a + b + 2.0) {
        (bt * betacf(a, b, x) / a).clamp(0.0, 1.0)
    } else {
        (1.0 - bt * betacf(b, a, 1.0 - x) / b).clamp(0.0, 1.0)
    }
}

fn betacf(a: f64, b: f64, x: f64) -> f64 {
    const MAX_ITER: usize = 200;
    const EPS: f64 = 3.0e-12;
    const FPMIN: f64 = 1.0e-30;

    let qab = a + b;
    let qap = a + 1.0;
    let qam = a - 1.0;
    let mut c = 1.0;
    let mut d = 1.0 - qab * x / qap;
    if d.abs() < FPMIN {
        d = FPMIN;
    }
    d = 1.0 / d;
    let mut h = d;

    for m in 1..=MAX_ITER {
        let mf = m as f64;
        let m2 = 2.0 * mf;
        let aa = mf * (b - mf) * x / ((qam + m2) * (a + m2));
        d = 1.0 + aa * d;
        if d.abs() < FPMIN {
            d = FPMIN;
        }
        c = 1.0 + aa / c;
        if c.abs() < FPMIN {
            c = FPMIN;
        }
        d = 1.0 / d;
        h *= d * c;

        let aa = -(a + mf) * (qab + mf) * x / ((a + m2) * (qap + m2));
        d = 1.0 + aa * d;
        if d.abs() < FPMIN {
            d = FPMIN;
        }
        c = 1.0 + aa / c;
        if c.abs() < FPMIN {
            c = FPMIN;
        }
        d = 1.0 / d;
        let del = d * c;
        h *= del;
        if (del - 1.0).abs() < EPS {
            break;
        }
    }
    h
}

fn ln_gamma(z: f64) -> f64 {
    const COEFFS: [f64; 9] = [
        0.999_999_999_999_809_9,
        676.520_368_121_885_1,
        -1_259.139_216_722_402_8,
        771.323_428_777_653_1,
        -176.615_029_162_140_6,
        12.507_343_278_686_905,
        -0.138_571_095_265_720_12,
        9.984_369_578_019_572e-6,
        1.505_632_735_149_311_6e-7,
    ];
    let z = z - 1.0;
    let mut x = COEFFS[0];
    for (idx, &coeff) in COEFFS.iter().enumerate().skip(1) {
        x += coeff / (z + idx as f64);
    }
    let t = z + 7.5;
    0.5 * (2.0 * std::f64::consts::PI).ln() + (z + 0.5) * t.ln() - t + x.ln()
}
