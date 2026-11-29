//! Forecast scoring. Numeric forecasts carry a point estimate and an 80%
//! interval (p10, p90); binary forecasts carry a probability that
//! "metric op threshold" will be true. Both are scored against the realized
//! value from the metric store.

use serde::Serialize;

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Score {
    pub outcome: Option<bool>,
    pub brier: Option<f64>,
    pub log_score: Option<f64>,
    pub abs_pct_error: Option<f64>,
    pub in_interval: Option<bool>,
}

pub fn holds(op: &str, value: f64, threshold: f64) -> Option<bool> {
    Some(match op {
        "<" => value < threshold,
        "<=" => value <= threshold,
        ">" => value > threshold,
        ">=" => value >= threshold,
        _ => return None,
    })
}

/// Score a binary forecast: Brier score (lower is better, 0.25 is a coin flip)
/// and log score (natural log of the probability given to what happened;
/// probabilities are clipped to [0.01, 0.99] so one bad call is not infinite).
pub fn score_binary(probability: f64, op: &str, threshold: f64, actual: f64) -> Option<Score> {
    let outcome = holds(op, actual, threshold)?;
    let p = probability.clamp(0.0, 1.0);
    let o = if outcome { 1.0 } else { 0.0 };
    let pc = p.clamp(0.01, 0.99);
    Some(Score {
        outcome: Some(outcome),
        brier: Some((p - o).powi(2)),
        log_score: Some(if outcome { pc.ln() } else { (1.0 - pc).ln() }),
        ..Default::default()
    })
}

/// Score a numeric forecast: absolute percentage error of the point estimate
/// and whether the realized value fell inside the 80% interval.
pub fn score_numeric(point: f64, p10: Option<f64>, p90: Option<f64>, actual: f64) -> Score {
    let ape = if actual != 0.0 {
        Some(((point - actual) / actual).abs())
    } else {
        None
    };
    let in_interval = match (p10, p90) {
        (Some(lo), Some(hi)) => Some(actual >= lo.min(hi) && actual <= hi.max(lo)),
        _ => None,
    };
    Score {
        abs_pct_error: ape,
        in_interval,
        ..Default::default()
    }
}

/// Market-relative prediction-market calibration score (Track D2):
/// compares agent probability against live market price and closing line value.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct MarketSkillScore {
    pub outcome: bool,
    pub agent_brier: f64,
    pub market_brier: f64,
    /// Positive means Cadre beat the market (Brier Skill Score = 1 - brier_agent / brier_market).
    pub brier_skill_vs_market: f64,
    /// Positive means Cadre achieved better log-score than the market.
    pub log_score_edge: f64,
    /// Closing-line value edge (positive if market moved toward Cadre's side by close).
    pub clv_edge: Option<f64>,
    /// Realized net return per $1 risked when betting YES (if p > market) or NO (if p < market).
    pub realized_net_pnl_per_unit: f64,
}

pub fn score_binary_vs_market(
    agent_prob: f64,
    market_prob: f64,
    closing_line_prob: Option<f64>,
    fee_bps: f64,
    outcome: bool,
) -> MarketSkillScore {
    let p = agent_prob.clamp(0.01, 0.99);
    let m = market_prob.clamp(0.01, 0.99);
    let o = if outcome { 1.0 } else { 0.0 };
    let agent_brier = (p - o).powi(2);
    let market_brier = (m - o).powi(2);
    let brier_skill = if market_brier > 1e-9 {
        1.0 - (agent_brier / market_brier)
    } else {
        0.0
    };
    let agent_log = if outcome { p.ln() } else { (1.0 - p).ln() };
    let market_log = if outcome { m.ln() } else { (1.0 - m).ln() };
    let direction = if p >= m { 1.0 } else { -1.0 };
    let clv_edge = closing_line_prob.map(|clv| direction * (clv.clamp(0.0, 1.0) - m));
    let fee = fee_bps / 10_000.0;
    let realized_pnl = if p >= m {
        // Bought YES at m
        (o - m) - m * fee
    } else {
        // Bought NO at (1 - m)
        ((1.0 - o) - (1.0 - m)) - (1.0 - m) * fee
    };
    MarketSkillScore {
        outcome,
        agent_brier,
        market_brier,
        brier_skill_vs_market: brier_skill,
        log_score_edge: agent_log - market_log,
        clv_edge,
        realized_net_pnl_per_unit: realized_pnl,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn binary_vs_market_measures_skill_and_clv() {
        let s = score_binary_vs_market(0.75, 0.50, Some(0.68), 20.0, true);
        assert!(s.brier_skill_vs_market > 0.7);
        assert!(s.log_score_edge > 0.3);
        assert!((s.clv_edge.unwrap() - 0.18).abs() < 1e-9);
        assert!(s.realized_net_pnl_per_unit > 0.49);
    }

    #[test]
    fn binary_scores() {
        let s = score_binary(0.8, ">", 100.0, 120.0).unwrap();
        assert_eq!(s.outcome, Some(true));
        assert!((s.brier.unwrap() - 0.04).abs() < 1e-12);
        assert!((s.log_score.unwrap() - 0.8f64.ln()).abs() < 1e-12);
        let s = score_binary(0.8, ">", 100.0, 90.0).unwrap();
        assert!((s.brier.unwrap() - 0.64).abs() < 1e-12);
        assert!(score_binary(0.5, "==", 1.0, 1.0).is_none());
        // Certainty that turns out wrong is clipped, not infinite.
        assert!(score_binary(1.0, "<", 0.0, 1.0)
            .unwrap()
            .log_score
            .unwrap()
            .is_finite());
    }

    #[test]
    fn numeric_scores() {
        let s = score_numeric(110.0, Some(95.0), Some(120.0), 100.0);
        assert!((s.abs_pct_error.unwrap() - 0.1).abs() < 1e-12);
        assert_eq!(s.in_interval, Some(true));
        assert_eq!(
            score_numeric(110.0, Some(105.0), Some(120.0), 100.0).in_interval,
            Some(false)
        );
    }
}
