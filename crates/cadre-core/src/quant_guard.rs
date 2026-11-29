//! Track B quant research & low-latency release safety engines:
//! - Multiple-testing accounting: Deflated Sharpe Ratio (DSR), Probability of
//!   Backtest Overfitting (PBO), Benjamini-Hochberg FDR
//! - Static lookahead & data-leakage linter for Python & SQL alpha code
//! - Transaction-cost, market-impact & AUM capacity simulator
//! - Tail-latency microbenchmark regression gate & PCAP/order replay stream diff gate

use serde::{Deserialize, Serialize};

fn norm_cdf(x: f64) -> f64 {
    let sign = if x < 0.0 { -1.0 } else { 1.0 };
    let z = x.abs() / std::f64::consts::SQRT_2;
    let t = 1.0 / (1.0 + 0.3275911 * z);
    let poly = t
        * (0.254829592
            + t * (-0.284496736 + t * (1.421413741 + t * (-1.453152027 + t * 1.061405429))));
    let erf = 1.0 - poly * (-z * z).exp();
    0.5 * (1.0 + sign * erf)
}

/// Inverse standard normal CDF (Acklam's rational approximation).
fn norm_inv(p: f64) -> f64 {
    let p = p.clamp(1e-12, 1.0 - 1e-12);
    let a = [
        -3.969683028665376e1,
        2.209460984245205e2,
        -2.759285104469687e2,
        1.383_577_518_672_69e2,
        -3.066479806614716e1,
        2.506628277459239e0,
    ];
    let b = [
        -5.447609879822406e1,
        1.615858368580409e2,
        -1.556989798598866e2,
        6.680131188771972e1,
        -1.328068155288572e1,
    ];
    let c = [
        -7.784894002430293e-3,
        -3.223964580411365e-1,
        -2.400758277161838e0,
        -2.549732539343734e0,
        4.374664141464968e0,
        2.938163982698783e0,
    ];
    let d = [
        7.784695709041462e-3,
        3.224671290700398e-1,
        2.445134137142996e0,
        3.754408661907416e0,
    ];
    let plow = 0.02425;
    let phigh = 1.0 - plow;
    if p < plow {
        let q = (-2.0 * p.ln()).sqrt();
        (((((c[0] * q + c[1]) * q + c[2]) * q + c[3]) * q + c[4]) * q + c[5])
            / ((((d[0] * q + d[1]) * q + d[2]) * q + d[3]) * q + 1.0)
    } else if p <= phigh {
        let q = p - 0.5;
        let r = q * q;
        (((((a[0] * r + a[1]) * r + a[2]) * r + a[3]) * r + a[4]) * r + a[5]) * q
            / (((((b[0] * r + b[1]) * r + b[2]) * r + b[3]) * r + b[4]) * r + 1.0)
    } else {
        let q = (-2.0 * (1.0 - p).ln()).sqrt();
        -(((((c[0] * q + c[1]) * q + c[2]) * q + c[3]) * q + c[4]) * q + c[5])
            / ((((d[0] * q + d[1]) * q + d[2]) * q + d[3]) * q + 1.0)
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MultipleTestingReport {
    pub observed_sharpe: f64,
    pub trials: usize,
    pub expected_max_sharpe_null: f64,
    pub deflated_sharpe_prob: f64,
    pub pbo_estimate: f64,
    pub passes_dsr_95: bool,
}

/// Bailey & López de Prado Deflated Sharpe Ratio (DSR) + CSCV-style PBO estimate.
pub fn deflated_sharpe_report(
    observed_sharpe: f64,
    n_obs: usize,
    trials: usize,
    sharpe_std_across_trials: f64,
    skewness: f64,
    kurtosis: f64,
    oos_rank_ratios: &[f64], // OOS rank / total models for top-IS models across splits (0..1)
) -> MultipleTestingReport {
    let n = (n_obs.max(2) - 1) as f64;
    let m = trials.max(1) as f64;
    let euler_gamma = std::f64::consts::EULER_GAMMA;
    let sr0 = if trials <= 1 {
        0.0
    } else {
        let z1 = norm_inv(1.0 - 1.0 / m);
        let z2 = norm_inv(1.0 - 1.0 / (m * std::f64::consts::E));
        sharpe_std_across_trials.max(0.05) * ((1.0 - euler_gamma) * z1 + euler_gamma * z2)
    };
    let denom_sq = (1.0 - skewness * observed_sharpe
        + ((kurtosis - 1.0) / 4.0) * observed_sharpe.powi(2))
    .max(1e-6);
    let z = ((observed_sharpe - sr0) * n.sqrt()) / denom_sq.sqrt();
    let dsr = norm_cdf(z);

    let pbo = if oos_rank_ratios.is_empty() {
        (1.0 - dsr).clamp(0.0, 1.0)
    } else {
        let below_median = oos_rank_ratios.iter().filter(|&&r| r < 0.5).count();
        below_median as f64 / oos_rank_ratios.len() as f64
    };

    MultipleTestingReport {
        observed_sharpe,
        trials,
        expected_max_sharpe_null: sr0,
        deflated_sharpe_prob: dsr,
        pbo_estimate: pbo,
        passes_dsr_95: dsr >= 0.95 && pbo <= 0.25,
    }
}

/// Benjamini-Hochberg FDR adjustment returning `(index, raw_p, q_value, significant)`.
pub fn benjamini_hochberg_fdr(p_values: &[f64], alpha: f64) -> Vec<(usize, f64, f64, bool)> {
    let m = p_values.len();
    if m == 0 {
        return vec![];
    }
    let mut indexed: Vec<(usize, f64)> = p_values.iter().copied().enumerate().collect();
    indexed.sort_by(|a, b| a.1.total_cmp(&b.1));
    let mut q = vec![1.0; m];
    let mut running_min = 1.0_f64;
    for rank_rev in (0..m).rev() {
        let rank = (rank_rev + 1) as f64;
        let val = (indexed[rank_rev].1 * (m as f64) / rank)
            .min(running_min)
            .min(1.0);
        running_min = val;
        q[rank_rev] = val;
    }
    let mut out: Vec<(usize, f64, f64, bool)> = indexed
        .into_iter()
        .zip(q)
        .map(|((idx, p), qv)| (idx, p, qv, qv <= alpha))
        .collect();
    out.sort_by_key(|x| x.0);
    out
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LookaheadFinding {
    pub line: usize,
    pub rule: String,
    pub severity: String, // error | warning
    pub snippet: String,
    pub explanation: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LookaheadLintReport {
    pub clean: bool,
    pub findings: Vec<LookaheadFinding>,
}

/// Static lookahead & data-leakage linter for Python and SQL research code.
pub fn lint_lookahead(code: &str) -> LookaheadLintReport {
    let mut findings = vec![];
    let checks: &[(&str, &str, &str, &str)] = &[
        (
            "shift(-",
            "negative_shift",
            "error",
            "Negative shift pulls future rows into current features",
        ),
        (
            "center=true",
            "centered_rolling",
            "error",
            "Centered rolling window looks forward in time",
        ),
        (
            ".bfill(",
            "backward_fill",
            "error",
            "Backward fill leaks future non-null values backward",
        ),
        (
            "method=\"bfill\"",
            "backward_fill",
            "error",
            "Backward fill leaks future non-null values backward",
        ),
        (
            "method='bfill'",
            "backward_fill",
            "error",
            "Backward fill leaks future non-null values backward",
        ),
        (
            "pct_change(-",
            "negative_pct_change",
            "error",
            "Negative pct_change computes future return as feature",
        ),
        (
            "lead(",
            "sql_lead_window",
            "error",
            "SQL LEAD() accesses future rows; verify strictly label-only",
        ),
        (
            "following",
            "sql_following_frame",
            "error",
            "SQL window frame with FOLLOWING reads future rows",
        ),
        (
            ".fit_transform(",
            "full_sample_fit_transform",
            "warning",
            "Ensure scaler/PCA fit_transform runs strictly inside train fold only",
        ),
        (
            "holdout",
            "holdout_reference",
            "error",
            "Direct reference to holdout partition inside worker code is prohibited",
        ),
    ];

    for (idx, raw_line) in code.lines().enumerate() {
        let trimmed = raw_line.trim();
        if trimmed.starts_with('#') || trimmed.starts_with("--") {
            continue;
        }
        let low = trimmed.to_lowercase().replace(' ', "");
        for (pat, rule, sev, exp) in checks {
            let pat_compact = pat.replace(' ', "");
            if low.contains(&pat_compact) {
                findings.push(LookaheadFinding {
                    line: idx + 1,
                    rule: (*rule).into(),
                    severity: (*sev).into(),
                    snippet: trimmed.chars().take(120).collect(),
                    explanation: (*exp).into(),
                });
            }
        }
    }

    let clean = !findings.iter().any(|f| f.severity == "error");
    LookaheadLintReport { clean, findings }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TcaTierResult {
    pub aum_usd: f64,
    pub participation_rate: f64,
    pub impact_bps: f64,
    pub total_cost_bps: f64,
    pub net_annual_sharpe: f64,
}

/// Square-root market impact + half-spread + fee simulator across AUM tiers.
#[allow(clippy::too_many_arguments)]
pub fn simulate_tca_capacity(
    gross_annual_return: f64,
    annual_vol: f64,
    daily_turnover: f64,
    adv_usd: f64,
    half_spread_bps: f64,
    fee_bps: f64,
    impact_coeff: f64,
    aum_tiers: &[f64],
) -> Vec<TcaTierResult> {
    let daily_vol = annual_vol / 252.0_f64.sqrt();
    aum_tiers
        .iter()
        .map(|&aum| {
            let daily_traded = aum * daily_turnover;
            let part = (daily_traded / adv_usd.max(1.0)).max(0.0);
            let impact_bps = impact_coeff * daily_vol * part.sqrt() * 10_000.0;
            let total_bps = half_spread_bps + fee_bps + impact_bps;
            let annual_drag = (total_bps / 10_000.0) * daily_turnover * 252.0;
            let net_sharpe = (gross_annual_return - annual_drag) / annual_vol.max(1e-9);
            TcaTierResult {
                aum_usd: aum,
                participation_rate: part,
                impact_bps,
                total_cost_bps: total_bps,
                net_annual_sharpe: net_sharpe,
            }
        })
        .collect()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LatencySnapshot {
    pub p50_ns: f64,
    pub p99_ns: f64,
    pub p999_ns: f64,
    pub hot_path_allocs: u64,
    pub llc_miss_rate: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LatencyGateVerdict {
    pub passed: bool,
    pub p99_delta_pct: f64,
    pub p999_delta_pct: f64,
    pub regressions: Vec<String>,
}

/// Microbenchmark & tail-latency regression gate (Track B3).
pub fn evaluate_latency_gate(
    base: &LatencySnapshot,
    candidate: &LatencySnapshot,
    max_p99_regression_pct: f64,
    max_p999_regression_pct: f64,
) -> LatencyGateVerdict {
    let p99_delta = (candidate.p99_ns - base.p99_ns) / base.p99_ns.max(1.0);
    let p999_delta = (candidate.p999_ns - base.p999_ns) / base.p999_ns.max(1.0);
    let mut regressions = vec![];
    if p99_delta > max_p99_regression_pct {
        regressions.push(format!(
            "p99 regressed +{:.2}% ({:.0}ns -> {:.0}ns)",
            p99_delta * 100.0,
            base.p99_ns,
            candidate.p99_ns
        ));
    }
    if p999_delta > max_p999_regression_pct {
        regressions.push(format!(
            "p99.9 regressed +{:.2}% ({:.0}ns -> {:.0}ns)",
            p999_delta * 100.0,
            base.p999_ns,
            candidate.p999_ns
        ));
    }
    if candidate.hot_path_allocs > base.hot_path_allocs {
        regressions.push(format!(
            "Hot-path heap allocations increased ({} -> {})",
            base.hot_path_allocs, candidate.hot_path_allocs
        ));
    }
    if candidate.llc_miss_rate > base.llc_miss_rate + 0.01 {
        regressions.push(format!(
            "LLC miss rate jumped {:.2}% -> {:.2}%",
            base.llc_miss_rate * 100.0,
            candidate.llc_miss_rate * 100.0
        ));
    }
    LatencyGateVerdict {
        passed: regressions.is_empty(),
        p99_delta_pct: p99_delta,
        p999_delta_pct: p999_delta,
        regressions,
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReplayOrderEvent {
    pub seq: u64,
    pub action: String, // new | cancel | replace | fill
    pub instrument: String,
    pub price_ticks: i64,
    pub qty: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ReplayDiffReport {
    pub identical: bool,
    pub base_count: usize,
    pub candidate_count: usize,
    pub mismatches: Vec<String>,
}

/// Historical market-data replay order-stream diff gate (PCAP/ITCH/OUCH).
pub fn diff_replay_streams(
    base: &[ReplayOrderEvent],
    candidate: &[ReplayOrderEvent],
) -> ReplayDiffReport {
    let mut mismatches = vec![];
    let n = base.len().max(candidate.len());
    for i in 0..n {
        match (base.get(i), candidate.get(i)) {
            (Some(a), Some(b)) if a != b => {
                mismatches.push(format!("idx {i}: base={a:?} != cand={b:?}"));
            }
            (Some(a), None) => mismatches.push(format!("idx {i}: missing in candidate ({a:?})")),
            (None, Some(b)) => mismatches.push(format!("idx {i}: extra in candidate ({b:?})")),
            _ => {}
        }
    }
    ReplayDiffReport {
        identical: mismatches.is_empty(),
        base_count: base.len(),
        candidate_count: candidate.len(),
        mismatches,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dsr_penalizes_heavy_multiple_testing() {
        let single = deflated_sharpe_report(1.8, 252, 1, 0.4, 0.0, 3.0, &[]);
        let mined = deflated_sharpe_report(1.8, 252, 500, 0.4, 0.0, 3.0, &[0.2, 0.3, 0.4]);
        assert!(single.deflated_sharpe_prob > 0.98);
        assert!(mined.deflated_sharpe_prob < single.deflated_sharpe_prob);
        assert!(!mined.passes_dsr_95);
    }

    #[test]
    fn bh_fdr_adjusts_monotonically() {
        let res = benjamini_hochberg_fdr(&[0.001, 0.02, 0.50, 0.04], 0.05);
        assert!(res[0].3);
        assert!(!res[2].3);
    }

    #[test]
    fn lookahead_linter_catches_python_and_sql_leakage() {
        let code = r#"
# safe comment with shift(-1)
df["feat"] = df["close"].shift(-1)
df["roll"] = df["x"].rolling(5, center=True).mean()
q = "SELECT LEAD(price, 1) OVER (ORDER BY ts) FROM bars"
"#;
        let rep = lint_lookahead(code);
        assert!(!rep.clean);
        assert_eq!(rep.findings.len(), 3);
    }

    #[test]
    fn tca_capacity_decays_sharpe_at_scale() {
        let tiers = simulate_tca_capacity(
            0.20,
            0.10,
            0.25,
            50_000_000.0,
            1.5,
            0.5,
            0.6,
            &[10_000_000.0, 500_000_000.0],
        );
        assert!(tiers[0].net_annual_sharpe > tiers[1].net_annual_sharpe);
    }

    #[test]
    fn latency_and_replay_gates_catch_regressions() {
        let base = LatencySnapshot {
            p50_ns: 400.0,
            p99_ns: 1_200.0,
            p999_ns: 2_500.0,
            hot_path_allocs: 0,
            llc_miss_rate: 0.02,
        };
        let bad = LatencySnapshot {
            p50_ns: 410.0,
            p99_ns: 1_500.0,
            p999_ns: 3_200.0,
            hot_path_allocs: 2,
            llc_miss_rate: 0.02,
        };
        let v = evaluate_latency_gate(&base, &bad, 0.05, 0.08);
        assert!(!v.passed);
        assert_eq!(v.regressions.len(), 3);

        let e1 = ReplayOrderEvent {
            seq: 1,
            action: "new".into(),
            instrument: "ESZ6".into(),
            price_ticks: 580000,
            qty: 5,
        };
        let mut e2 = e1.clone();
        e2.qty = 6;
        let d = diff_replay_streams(&[e1], &[e2]);
        assert!(!d.identical);
    }
}
